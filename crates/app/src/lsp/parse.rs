//! Turning server responses into editor types: completions and snippets, locations,
//! symbols, edits, hints, lenses, semantic tokens.

use serde_json::Value;

use super::{Range16, modifier_flags, path_to_uri, uri_to_path};

// --- Diagnostics ---

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Diagnostic {
    /// (line, UTF-16 column), as the server sent it.
    pub start: (u32, u32),
    pub end: (u32, u32),
    /// 1 error, 2 warning, 3 information, 4 hint.
    pub severity: u8,
    pub message: String,
    pub source: Option<String>,
    /// The diagnostic's code (`E0382`), numbers as text.
    pub code: Option<String>,
    /// Where the server explains the code (`codeDescription.href`), when it is a web link.
    pub code_href: Option<String>,
    /// Secondary locations ("value moved here"), at most `MAX_RELATED`.
    pub related: Vec<Related>,
    /// How many more related locations the server sent beyond `related`.
    pub more_related: usize,
    /// The complete compiler output (`data.rendered`), without terminal colour codes, at most `MAX_RENDERED` bytes.
    pub rendered: Option<std::sync::Arc<str>>,
}

/// A location that explains a diagnostic.
#[derive(Debug, Clone, PartialEq)]
pub struct Related {
    pub path: String,
    pub start: (u32, u32),
    pub end: (u32, u32),
    pub message: String,
}

/// Per diagnostic, a server cannot make the editor hold more than this.
pub const MAX_RELATED: usize = 20;
pub const MAX_RELATED_CHARS: usize = 2000;
pub const MAX_RENDERED: usize = 64 * 1024;

impl Diagnostic {
    /// The message with its code in front: `E0382: borrow of moved value`.
    pub fn headline(&self) -> String {
        match &self.code {
            Some(code) => format!("{code}: {}", self.message),
            None => self.message.clone(),
        }
    }

    /// The text *Copy Full Diagnostic* puts on the clipboard: the compiler's own output when the server sent it, otherwise
    /// `error[E0382]: message` with one `  --> path:line:col: message` line per related location (paths as `related_path`).
    pub fn full_text(&self, root: Option<&str>) -> String {
        if let Some(r) = &self.rendered {
            return r.to_string();
        }
        // Compiler output words, the same in every interface language.
        let kind = match self.severity {
            1 => "error",
            2 => "warning",
            3 => "info",
            _ => "hint",
        };
        let mut out = match &self.code {
            Some(code) => format!("{kind}[{code}]: {}", self.message),
            None => format!("{kind}: {}", self.message),
        };
        for r in &self.related {
            out.push_str(&format!("\n  --> {}:{}:{}: {}", related_path(&r.path, root), r.start.0.saturating_add(1), r.start.1.saturating_add(1), r.message));
        }
        out
    }
}

/// A related location's path for display: relative to the workspace root when inside it, absolute otherwise.
pub fn related_path<'a>(path: &'a str, root: Option<&str>) -> &'a str {
    root.and_then(|r| path.strip_prefix(&format!("{}/", r.trim_end_matches('/')))).unwrap_or(path)
}

/// One row under a diagnostic: `line 12: value moved here` in the same file, `src/lib.rs:12: value moved here` elsewhere.
pub fn related_label(r: &Related, file: &str, root: Option<&str>) -> String {
    if r.path == file {
        crate::i18n::tf("line {0}: {1}", &[&r.start.0.saturating_add(1), &r.message])
    } else {
        format!("{}:{}: {}", related_path(&r.path, root), r.start.0.saturating_add(1), r.message)
    }
}

/// Removes terminal escape sequences (colours, cursor moves, titles) from compiler output.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters, then one final byte in @..~.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: up to BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            // Any other escape is two characters long.
            _ => {}
        }
    }
    out
}

fn position(v: &Value) -> (u32, u32) {
    (v["line"].as_u64().unwrap_or(0) as u32, v["character"].as_u64().unwrap_or(0) as u32)
}

pub fn parse_range(v: &Value) -> Range16 {
    (position(&v["start"]), position(&v["end"]))
}

/// A `TextEdit[]` answer (formatting): an answer that is not a list is no edits.
pub fn parse_text_edits(v: &Value) -> Vec<(Range16, String)> {
    v.as_array().map(|a| a.iter().map(|e| (parse_range(&e["range"]), e["newText"].as_str().unwrap_or_default().to_string())).collect()).unwrap_or_default()
}

/// Whether `parse_related` would keep this entry (checked without building it, for the count beyond the limit).
fn is_related(v: &Value) -> bool {
    let location = &v["location"];
    location["range"].is_object() && location["uri"].as_str().is_some_and(|u| uri_to_path(u).is_some())
}

fn parse_related(v: &Value) -> Option<Related> {
    if !is_related(v) {
        return None;
    }
    let location = &v["location"];
    let path = uri_to_path(location["uri"].as_str()?)?;
    let range = &location["range"];
    let (start, end) = parse_range(range);
    Some(Related { path, start, end, message: super::clip_text(v["message"].as_str().unwrap_or_default(), MAX_RELATED_CHARS) })
}

fn parse_diagnostic(d: &Value) -> Diagnostic {
    let (start, end) = parse_range(&d["range"]);
    // Only the kept entries are built; the rest are counted.
    let all = d["relatedInformation"].as_array().map(Vec::as_slice).unwrap_or_default();
    let related: Vec<Related> = all.iter().filter_map(parse_related).take(MAX_RELATED).collect();
    let more_related = all.iter().filter(|v| is_related(v)).count() - related.len();
    let code = match &d["code"] {
        Value::String(c) if !c.is_empty() => Some(super::clip_text(c, 100)),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let rendered = d["data"]["rendered"].as_str().map(strip_ansi).filter(|r| !r.trim().is_empty()).map(|mut text| {
        if text.len() > MAX_RENDERED {
            let mut end = MAX_RENDERED;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push('…');
        }
        std::sync::Arc::from(text)
    });
    let code_href = d["codeDescription"]["href"].as_str().filter(|h| h.starts_with("https://") || h.starts_with("http://")).map(|h| super::clip_text(h, 500));
    Diagnostic {
        start,
        end,
        severity: d["severity"].as_u64().unwrap_or(1).clamp(1, 4) as u8,
        message: d["message"].as_str().unwrap_or_default().to_string(),
        source: d["source"].as_str().map(str::to_string),
        code,
        code_href,
        related,
        more_related,
        rendered,
    }
}

pub fn parse_diagnostics(params: &Value) -> Option<(String, Vec<Diagnostic>)> {
    let path = uri_to_path(params["uri"].as_str()?)?;
    let diags = params["diagnostics"].as_array()?.iter().map(parse_diagnostic).collect();
    Some((path, diags))
}

// --- Parsing responses ---

/// Completion suggestion: the edit to apply, the server's range or the word start.
#[derive(Debug, Clone, PartialEq)]
pub struct CompletionItem {
    pub label: String,
    pub detail: Option<String>,
    /// LSP CompletionItemKind (3 function, 6 variable...).
    pub kind: u8,
    pub filter: String,
    pub sort: String,
    /// Text to insert (expanded form if it is a snippet) and the cursor position within it (characters).
    pub insert: String,
    pub cursor: Option<usize>,
    /// Snippet tab stops (character ranges within the text, in navigation order).
    pub stops: Vec<(u32, std::ops::Range<usize>)>,
    /// Range given by the server (if absent, the word being typed is replaced).
    pub range: Option<Range16>,
    /// Additional edits such as auto-import.
    pub extra: Vec<(Range16, String)>,
    /// Documentation (converted to plain text); shown next to the selected item.
    pub doc: Option<String>,
    /// The server's original item for `completionItem/resolve` (only those carrying `data`).
    pub resolve: Option<std::sync::Arc<Value>>,
    /// The code extension that offered it; `None` for the language server's or the document's.
    pub source: Option<String>,
}

impl CompletionItem {
    /// The detail with the extension that offered the item, as screen readers hear it.
    pub fn shown_detail(&self) -> Option<String> {
        match (&self.detail, &self.source) {
            (d, None) => d.clone(),
            (None, Some(s)) => Some(s.clone()),
            (Some(d), Some(s)) => Some(format!("{d} · {s}")),
        }
    }
}

/// Words in the document when there is no language server (VS Code `editor.wordBasedSuggestions`).
/// `text`: the text around the cursor, `cursor`: byte position within it. Excludes the word
/// being typed (the one containing the cursor); words near the cursor come first. At most `limit` words.
pub fn buffer_words(text: &str, cursor: usize, limit: usize) -> Vec<CompletionItem> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    // What is typed of the word before the cursor; another copy of it (a mirrored snippet stop repeats it as it is
    // typed) is no suggestion.
    let cursor = cursor.min(text.len());
    let typed_start = text[..cursor].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(cursor, |(i, _)| i);
    let typed = &text[typed_start..cursor];
    let mut best: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        match (is_word(c), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                start = None;
                let word = &text[s..i];
                // The word containing the cursor is the one being typed; single letters and numbers are not suggestions.
                if (s..=i).contains(&cursor) || (!typed.is_empty() && word == typed) || word.chars().count() < 2 || word.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let dist = if i <= cursor { cursor - i } else { s - cursor };
                best.entry(word).and_modify(|d| *d = (*d).min(dist)).or_insert(dist);
            }
            _ => {}
        }
    }
    let mut words: Vec<(&str, usize)> = best.into_iter().collect();
    words.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(b.0)));
    words.truncate(limit);
    words
        .into_iter()
        .enumerate()
        .map(|(rank, (w, _))| CompletionItem {
            label: w.to_string(),
            detail: None,
            kind: 1, // text
            filter: w.to_string(),
            sort: format!("{rank:06}"),
            insert: w.to_string(),
            cursor: None,
            stops: Vec::new(),
            range: None,
            extra: Vec::new(),
            doc: None,
            resolve: None,
            source: None,
        })
        .collect()
}

pub fn parse_completions(v: &Value) -> (Vec<CompletionItem>, bool) {
    let (items, incomplete) = match v {
        Value::Array(a) => (a.as_slice(), false),
        Value::Object(_) => (v["items"].as_array().map(Vec::as_slice).unwrap_or(&[]), v["isIncomplete"].as_bool().unwrap_or(false)),
        _ => (&[][..], false),
    };
    let out = items
        .iter()
        .enumerate()
        .map(|(idx, it)| {
            let label = it["label"].as_str().unwrap_or_default().to_string();
            let snippet = it["insertTextFormat"].as_u64() == Some(2);
            let (raw, range) = match it.get("textEdit") {
                Some(te) if te.is_object() => {
                    let r = if te.get("range").is_some() { &te["range"] } else { &te["replace"] };
                    (te["newText"].as_str().unwrap_or(&label).to_string(), Some(parse_range(r)))
                }
                _ => (it["insertText"].as_str().unwrap_or(&label).to_string(), None),
            };
            let (insert, stops) = if snippet { parse_snippet(&raw) } else { (raw, Vec::new()) };
            let cursor = stops.first().map(|(_, r)| r.start);
            let extra = it["additionalTextEdits"]
                .as_array()
                .map(|a| a.iter().map(|e| (parse_range(&e["range"]), e["newText"].as_str().unwrap_or_default().to_string())).collect())
                .unwrap_or_default();
            CompletionItem {
                filter: it["filterText"].as_str().unwrap_or(&label).to_string(),
                sort: it["sortText"].as_str().unwrap_or(&label).to_string(),
                detail: it["detail"].as_str().map(|d| d.lines().next().unwrap_or(d).to_string()),
                kind: it["kind"].as_u64().unwrap_or(0) as u8,
                label,
                insert,
                cursor,
                stops,
                range,
                extra,
                doc: it.get("documentation").and_then(|d| hover_text(&serde_json::json!({ "contents": d }))).filter(|d| !d.trim().is_empty()),
                resolve: (idx < 1000).then(|| it.get("data").map(|_| std::sync::Arc::new(it.clone()))).flatten(),
                source: None,
            }
        })
        .collect();
    (out, incomplete)
}

/// Expand a snippet to plain text: `${1:name}` → `name`, `$1`/`$0` vanish; the cursor goes to the first
/// tab stop (or `$0` if none). Nested and choice stops are simplified.
#[cfg(test)]
pub fn expand_snippet(s: &str) -> (String, Option<usize>) {
    let (text, stops) = parse_snippet(s);
    (text, stops.first().map(|(_, r)| r.start))
}

/// Snippet → (text, tab stops). Stops are ordered: 1, 2, … then $0; each is a character range
/// within the text (the placeholder's default text; empty for `$1`). Nested
/// placeholders are resolved, and the first of the choices (`${1|a,b|}`) is written. Variables are not known here:
/// `${NAME:default}` writes its default, `${NAME}` nothing and `$NAME` stays as written.
pub fn parse_snippet(s: &str) -> (String, Vec<(u32, std::ops::Range<usize>)>) {
    parse_snippet_with(s, &|_| None)
}

/// `parse_snippet` with variables: `variable(name)` is a variable's value, `None` when `name` is none. A value is written
/// as it is (a `$1` or `}` in it stays text); an empty one gives way to the default of `${NAME:default}`. A variable with a
/// transform (`${NAME/…/…/}`) writes nothing.
pub fn parse_snippet_with(s: &str, variable: &dyn Fn(&str) -> Option<String>) -> (String, Vec<(u32, std::ops::Range<usize>)>) {
    /// Where the name starting at `from` ends: letters, digits and `_`.
    fn name_end(chars: &[char], from: usize) -> usize {
        chars[from..].iter().position(|c| !(c.is_ascii_alphanumeric() || *c == '_')).map_or(chars.len(), |n| from + n)
    }
    /// The `}` closing the `${` whose body starts at `from` (nested `${…}`, `\${` and `\}` skipped).
    fn closing_brace(chars: &[char], from: usize) -> usize {
        let (mut j, mut depth, mut after_dollar) = (from, 0usize, false);
        while j < chars.len() {
            let c = chars[j];
            match c {
                '\\' => j += 1,
                '{' if after_dollar => depth += 1,
                '}' if depth == 0 => return j,
                '}' => depth -= 1,
                _ => {}
            }
            after_dollar = c == '$';
            j += 1;
        }
        chars.len()
    }
    /// Past the regular expression of a transform that starts at `from` (on its `/`): it may hold `{` and `}` of its own.
    fn past_regex(chars: &[char], from: usize) -> usize {
        let mut j = from + 1;
        while j < chars.len() && chars[j] != '/' {
            j += if chars[j] == '\\' { 2 } else { 1 };
        }
        j
    }
    struct Out<'v> {
        text: String,
        count: usize,
        stops: Vec<(u32, std::ops::Range<usize>)>,
        variable: &'v dyn Fn(&str) -> Option<String>,
        /// What a bare `$n` / `${n}` writes: the text its placeholder elsewhere has (found by a first pass).
        mirrored: std::collections::HashMap<u32, String>,
    }
    impl Out<'_> {
        fn push(&mut self, c: char) {
            self.text.push(c);
            self.count += 1;
        }
        fn push_str(&mut self, s: &str) {
            self.text.push_str(s);
            self.count += s.chars().count();
        }
        /// A stop without text of its own: it repeats its placeholder's.
        fn mirror(&mut self, n: u32) {
            let start = self.count;
            if let Some(text) = self.mirrored.get(&n).cloned() {
                self.push_str(&text);
            }
            self.stops.push((n, start..self.count));
        }
    }
    fn parse(chars: &[char], i: &mut usize, out: &mut Out<'_>, until_brace: bool) {
        while *i < chars.len() {
            let c = chars[*i];
            if until_brace && c == '}' {
                return;
            }
            if c == '\\' && *i + 1 < chars.len() {
                out.push(chars[*i + 1]);
                *i += 2;
                continue;
            }
            if c == '$' && *i + 1 < chars.len() && chars[*i + 1].is_ascii_digit() {
                let mut j = *i + 1;
                let mut n = 0u32;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    n = n * 10 + chars[j].to_digit(10).unwrap_or(0);
                    j += 1;
                }
                out.mirror(n);
                *i = j;
                continue;
            }
            // `$NAME`: the variable's value; a name that is no variable stays as written.
            if c == '$' && chars.get(*i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == '_') {
                let end = name_end(chars, *i + 1);
                let name: String = chars[*i + 1..end].iter().collect();
                if let Some(value) = (out.variable)(&name) {
                    out.push_str(&value);
                    *i = end;
                    continue;
                }
            }
            if c == '$' && *i + 1 < chars.len() && chars[*i + 1] == '{' {
                let mut j = *i + 2;
                let mut n = 0u32;
                let digits = j;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    n = n * 10 + chars[j].to_digit(10).unwrap_or(0);
                    j += 1;
                }
                let start = out.count;
                if j == digits {
                    // `${NAME}`, `${NAME:default}` or `${NAME/transform/}`.
                    let end = name_end(chars, j);
                    let name: String = chars[j..end].iter().collect();
                    let value = (out.variable)(&name).filter(|v| !v.is_empty());
                    match (chars.get(end), value) {
                        (Some(':'), None) => {
                            *i = end + 1;
                            parse(chars, i, out, true);
                            *i += 1;
                        }
                        (Some(':' | '}'), Some(value)) => {
                            out.push_str(&value);
                            *i = closing_brace(chars, end) + 1;
                        }
                        (Some('/'), _) => *i = closing_brace(chars, past_regex(chars, end)) + 1,
                        _ => *i = closing_brace(chars, end) + 1,
                    }
                    continue;
                }
                match chars.get(j) {
                    Some(':') => {
                        *i = j + 1;
                        parse(chars, i, out, true);
                        j = *i;
                    }
                    Some('|') => {
                        j += 1;
                        while j < chars.len() && chars[j] != ',' && chars[j] != '|' {
                            out.push(chars[j]);
                            j += 1;
                        }
                        while j < chars.len() && chars[j] != '}' {
                            j += 1;
                        }
                    }
                    Some('}') => {
                        out.mirror(n);
                        *i = j + 1;
                        continue;
                    }
                    _ => {}
                }
                out.stops.push((n, start..out.count));
                *i = j + 1;
                continue;
            }
            out.push(c);
            *i += 1;
        }
    }
    let chars: Vec<char> = s.chars().collect();
    let run = |mirrored| {
        let mut out = Out { text: String::new(), count: 0, stops: Vec::new(), variable, mirrored };
        parse(&chars, &mut 0, &mut out, false);
        (out.text, out.stops)
    };
    let (first, first_stops) = run(std::collections::HashMap::new());
    // A placeholder's text, for the bare stops of the same number (`${1:ad} = $1` writes `ad = ad`); the first one wins.
    let mut mirrored = std::collections::HashMap::new();
    if first_stops.iter().any(|(n, r)| r.is_empty() && first_stops.iter().any(|(m, q)| m == n && !q.is_empty())) {
        let first: Vec<char> = first.chars().collect();
        for (n, r) in first_stops.iter().filter(|(_, r)| !r.is_empty()) {
            mirrored.entry(*n).or_insert_with(|| first[r.clone()].iter().collect::<String>());
        }
    }
    let (text, mut stops) = if mirrored.is_empty() { (first, first_stops) } else { run(mirrored) };
    // Every place of a stop is kept (they are edited together), but only the first `$0`; order is 1, 2, … with 0 last,
    // each stop's places in text order.
    let mut seen_end = false;
    stops.retain(|(n, _)| *n != 0 || !std::mem::replace(&mut seen_end, true));
    stops.sort_by_key(|(n, r)| (if *n == 0 { u32::MAX } else { *n }, r.start));
    (text, stops)
}

/// Hover contents → plain text (markdown markup is simplified).
pub fn hover_text(v: &Value) -> Option<String> {
    fn piece(v: &Value) -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Object(o) => o.get("value").and_then(Value::as_str).map(str::to_string),
            _ => None,
        }
    }
    let contents = &v["contents"];
    let text = match contents {
        Value::Array(a) => a.iter().filter_map(piece).collect::<Vec<_>>().join("\n\n"),
        other => piece(other)?,
    };
    // Reduce markdown to plain text: code fences, heading markers, separators,
    // inline code and bold markers go away; consecutive blank lines collapse to one.
    let mut lines: Vec<String> = Vec::new();
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with("```") || matches!(t.trim(), "---" | "***" | "___") {
            continue;
        }
        let l = l.trim_start_matches('#').trim_start_matches(' ');
        let l = l.replace("**", "").replace('`', "");
        if l.trim().is_empty() && lines.last().is_none_or(|p| p.trim().is_empty()) {
            continue;
        }
        lines.push(l);
    }
    let out = lines.join("\n").trim().to_string();
    (!out.is_empty()).then_some(out)
}

/// Definition locations: Location, Location[] or LocationLink[]. (path, start)
pub fn parse_locations(v: &Value) -> Vec<(String, (u32, u32))> {
    let one = |l: &Value| -> Option<(String, (u32, u32))> {
        let uri = l["uri"].as_str().or(l["targetUri"].as_str())?;
        let range = if l.get("targetSelectionRange").is_some() { &l["targetSelectionRange"] } else { &l["range"] };
        Some((uri_to_path(uri)?, parse_range(range).0))
    };
    match v {
        Value::Array(a) => a.iter().filter_map(one).collect(),
        Value::Object(_) => one(v).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Expansions longer than this are cut (a recursive derive can expand to megabytes).
pub const MAX_EXPANSION: usize = 4 * 1024 * 1024;

/// rust-analyzer's `rust-analyzer/expandMacro` reply → (macro name, expanded text); `None` for `null` or any other shape.
/// Text over `MAX_EXPANSION` bytes is cut at a line and ends with a `// … (truncated)` line.
pub fn parse_expansion(v: &Value) -> Option<(String, String)> {
    let name = v["name"].as_str()?.trim();
    let text = v["expansion"].as_str()?;
    if name.is_empty() {
        return None;
    }
    let text = if text.len() > MAX_EXPANSION {
        let mut end = MAX_EXPANSION;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let cut = text[..end].rfind('\n').map_or(end, |i| i + 1);
        format!("{}// … (truncated)\n", &text[..cut])
    } else {
        text.to_string()
    };
    Some((name.to_string(), text))
}

/// The scratch file name for an expansion: `vec!.expansion.rs` (whether the server names it `vec` or `vec!`). Characters
/// that do not belong in a file name become `_`.
pub fn expansion_file_name(name: &str) -> String {
    let safe: String = name.trim_end_matches('!').chars().take(100).map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    format!("{}!.expansion.rs", if safe.is_empty() { "macro" } else { &safe })
}

/// WorkspaceEdit → edits per file. `changes` and `documentChanges`
/// (TextDocumentEdit) are supported; file create/delete/move is counted but not applied.
pub fn parse_workspace_edit(v: &Value) -> (Vec<(String, Vec<(Range16, String)>)>, usize) {
    let mut out: Vec<(String, Vec<(Range16, String)>)> = Vec::new();
    let mut skipped = 0;
    let mut add = |uri: &str, edits: &Value| {
        let Some(path) = uri_to_path(uri) else { return };
        let list: Vec<(Range16, String)> = edits
            .as_array()
            .map(|a| a.iter().map(|e| (parse_range(&e["range"]), e["newText"].as_str().unwrap_or_default().to_string())).collect())
            .unwrap_or_default();
        match out.iter_mut().find(|(p, _)| *p == path) {
            Some((_, l)) => l.extend(list),
            None => out.push((path, list)),
        }
    };
    if let Some(changes) = v["changes"].as_object() {
        for (uri, edits) in changes {
            add(uri, edits);
        }
    }
    if let Some(dc) = v["documentChanges"].as_array() {
        for d in dc {
            match d["textDocument"]["uri"].as_str() {
                Some(uri) => add(uri, &d["edits"]),
                None => skipped += 1, // create / rename / delete
            }
        }
    }
    (out, skipped)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub detail: String,
    pub kind: u8,
    pub line: u32,
    pub col: u32,
    /// The last line of the symbol's range (its own line when the server gave none).
    pub end_line: u32,
    pub depth: usize,
}

pub fn symbol_kind(kind: u8) -> &'static str {
    match kind {
        1 => crate::i18n::t("file"),
        2 => crate::i18n::t("module"),
        3 => crate::i18n::t("namespace"),
        4 => crate::i18n::t("package"),
        5 => crate::i18n::t("class"),
        6 => crate::i18n::t("method"),
        7 => crate::i18n::t("property"),
        8 => crate::i18n::t("field"),
        9 => crate::i18n::t("constructor"),
        10 => crate::i18n::t("enum"),
        11 => crate::i18n::t("interface"),
        12 => crate::i18n::t("function"),
        13 => crate::i18n::t("variable"),
        14 => crate::i18n::t("constant"),
        15 => crate::i18n::t("string"),
        22 => crate::i18n::t("enum member"),
        23 => crate::i18n::t("struct"),
        24 => crate::i18n::t("event"),
        25 => crate::i18n::t("operator"),
        26 => crate::i18n::t("type parameter"),
        _ => crate::i18n::t("symbol"),
    }
}

/// DocumentSymbol[] (nested) or SymbolInformation[] → flat list in document order.
pub fn parse_symbols(v: &Value) -> Vec<Symbol> {
    fn walk(items: &[Value], depth: usize, out: &mut Vec<Symbol>) {
        for it in items {
            let range = if it.get("selectionRange").is_some() { &it["selectionRange"] } else { &it["location"]["range"] };
            let (line, col) = parse_range(range).0;
            let full = if it.get("range").is_some() { &it["range"] } else { &it["location"]["range"] };
            let end_line = if full.is_object() { parse_range(full).1.0.max(line) } else { line };
            out.push(Symbol {
                name: it["name"].as_str().unwrap_or_default().to_string(),
                detail: it["detail"].as_str().or(it["containerName"].as_str()).unwrap_or_default().to_string(),
                kind: it["kind"].as_u64().unwrap_or(0) as u8,
                line,
                col,
                end_line,
                depth,
            });
            if let Some(children) = it["children"].as_array() {
                walk(children, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(a) = v.as_array() {
        walk(a, 0, &mut out);
    }
    // Stable, and a symbol before the ones it holds when they start at the same place.
    out.sort_by_key(|s| (s.line, s.col, s.depth));
    out
}

/// A symbol found in the project (`workspace/symbol`).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub container: String,
    pub kind: u8,
    pub path: String,
    pub line: u32,
    pub col: u32,
}

/// SymbolInformation[] or WorkspaceSymbol[] (the location may be just a `uri`:
/// then the start of the file). The server's order is kept.
pub fn parse_workspace_symbols(v: &Value) -> Vec<WorkspaceSymbol> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|it| {
            let loc = &it["location"];
            let path = uri_to_path(loc["uri"].as_str()?)?;
            let (line, col) = if loc.get("range").is_some() { parse_range(&loc["range"]).0 } else { (0, 0) };
            Some(WorkspaceSymbol {
                name: it["name"].as_str()?.to_string(),
                container: it["containerName"].as_str().unwrap_or_default().to_string(),
                kind: it["kind"].as_u64().unwrap_or(0) as u8,
                path,
                line,
                col,
            })
        })
        .collect()
}

/// Code action: the edit may come ready-made or `codeAction/resolve` may be needed.
#[derive(Debug, Clone)]
pub struct CodeAction {
    pub title: String,
    pub kind: String,
    pub preferred: bool,
    pub raw: Value,
}

pub fn parse_code_actions(v: &Value) -> Vec<CodeAction> {
    let mut out: Vec<CodeAction> = v
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|it| it["disabled"].is_null())
                .map(|it| CodeAction {
                    title: it["title"].as_str().unwrap_or_default().to_string(),
                    kind: it["kind"].as_str().unwrap_or_default().to_string(),
                    preferred: it["isPreferred"].as_bool().unwrap_or(false),
                    raw: it.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    // Preferred and quick fixes first.
    out.sort_by_key(|a| (!a.preferred, !a.kind.starts_with("quickfix")));
    out
}

/// Signature help: (label, byte range of the active parameter within the label).
/// Hint placed at the end of a line (inlay hint): 0-based line, label, kind (1 type, 2 parameter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    pub line: usize,
    pub label: String,
    pub kind: u8,
}

pub fn parse_inlay_hints(v: &Value) -> Vec<InlayHint> {
    let Some(a) = v.as_array() else { return Vec::new() };
    let mut out: Vec<InlayHint> = a
        .iter()
        .filter_map(|h| {
            let line = h["position"]["line"].as_u64()? as usize;
            let label = match &h["label"] {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts.iter().filter_map(|p| p["value"].as_str()).collect::<String>(),
                _ => return None,
            };
            let label = label.trim().to_string();
            (!label.is_empty()).then(|| InlayHint { line, label, kind: h["kind"].as_u64().unwrap_or(1) as u8 })
        })
        .take(20_000)
        .collect();
    out.sort_by_key(|h| h.line);
    out
}

/// `foldingRange` response: (first line, last line); single-line ranges are dropped.
pub fn parse_folding_ranges(v: &Value) -> Vec<(usize, usize)> {
    let Some(a) = v.as_array() else { return Vec::new() };
    let mut out: Vec<(usize, usize)> =
        a.iter().filter_map(|r| Some((r["startLine"].as_u64()? as usize, r["endLine"].as_u64()? as usize))).filter(|(s, e)| e > s).collect();
    out.sort_unstable();
    out
}

/// `documentLink` response: (range, target URI). Links without a target are dropped.
pub fn parse_document_links(v: &Value) -> Vec<(Range16, String)> {
    let Some(a) = v.as_array() else { return Vec::new() };
    a.iter().filter_map(|l| Some((parse_range(&l["range"]), l["target"].as_str()?.to_string()))).take(20_000).collect()
}

/// `prepareRename` response: `None` cannot be renamed; `Some(None)` word at the position;
/// `Some(Some(range))` the range the server indicated.
pub fn parse_prepare_rename(v: &Value) -> Option<Option<Range16>> {
    if v.is_null() {
        return None;
    }
    if v["defaultBehavior"].as_bool() == Some(true) {
        return Some(None);
    }
    if v.get("range").is_some() {
        return Some(Some(parse_range(&v["range"])));
    }
    if v.get("start").is_some() {
        return Some(Some(parse_range(v)));
    }
    Some(None)
}

/// Rewrite the URIs under `old` (file or folder) in a `WorkspaceEdit` to be under `new`
/// (for `willRenameFiles` edits applied after a move).
pub fn remap_edit_uris(edit: &Value, old: &str, new: &str) -> Value {
    let (old_uri, new_uri) = (path_to_uri(old), path_to_uri(new));
    let map = |uri: &str| -> String {
        if uri == old_uri {
            new_uri.clone()
        } else if let Some(rest) = uri.strip_prefix(&format!("{}/", old_uri.trim_end_matches('/'))) {
            format!("{}/{rest}", new_uri.trim_end_matches('/'))
        } else {
            uri.to_string()
        }
    };
    // The edit comes from the server and can have any shape: only the parts that are what they should be are changed
    // (indexing a non-object for writing would panic).
    let mut out = edit.clone();
    if let Some(changes) = out.get_mut("changes").and_then(Value::as_object_mut) {
        *changes = std::mem::take(changes).into_iter().map(|(k, v)| (map(&k), v)).collect();
    }
    if let Some(docs) = out.get_mut("documentChanges").and_then(Value::as_array_mut) {
        for d in docs {
            if let Some(uri) = d.get_mut("textDocument").and_then(|t| t.get_mut("uri"))
                && let Some(u) = uri.as_str().map(map)
            {
                *uri = Value::String(u);
            }
        }
    }
    out
}

/// Call / type hierarchy response → (file, (line, column)). `key`: the item inside the entry
/// (`from`, `to`); `None`: the entry itself is the item. Position is the start of the item's `selectionRange`.
pub fn parse_hierarchy(v: &Value, key: Option<&str>) -> Vec<(String, (u32, u32))> {
    let Some(a) = v.as_array() else { return Vec::new() };
    a.iter()
        .filter_map(|e| {
            let item = key.map_or(e, |k| &e[k]);
            let path = uri_to_path(item["uri"].as_str()?)?;
            let start = if item["selectionRange"].is_object() { &item["selectionRange"]["start"] } else { &item["range"]["start"] };
            Some((path, (start["line"].as_u64()? as u32, start["character"].as_u64().unwrap_or(0) as u32)))
        })
        .collect()
}

/// Code lens: line, title and the command to run (the `command` object).
#[derive(Debug, Clone, PartialEq)]
pub struct Lens {
    pub line: usize,
    pub title: String,
    pub command: Value,
}

/// `codeLens` response. Items without a command (unresolved) go to the `unresolved` list in raw form.
pub fn parse_code_lenses(v: &Value) -> (Vec<Lens>, Vec<Value>) {
    let (mut lenses, mut unresolved) = (Vec::new(), Vec::new());
    for item in v.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let Some(line) = item["range"]["start"]["line"].as_u64().map(|l| l as usize) else { continue };
        match item["command"]["title"].as_str() {
            Some(t) if !t.is_empty() => lenses.push(Lens { line, title: t.to_string(), command: item["command"].clone() }),
            _ => unresolved.push(item.clone()),
        }
    }
    (lenses, unresolved)
}

/// Semantic token: line, start column (UTF-16), length (UTF-16), type name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemToken {
    pub line: usize,
    pub start: u32,
    pub len: u32,
    pub kind: String,
    /// The `MOD_*` flags of the modifiers the editor draws (`unsafe`, `mutable`, `consuming`).
    pub mods: u8,
}

/// `semanticTokens/full` data (relative quintuples) → tokens. `legend`: the server's type table; `modifiers`: its modifier
/// table, whose bit `i` in a token's set is the modifier `modifiers[i]`.
pub fn decode_semantic_tokens(data: &Value, legend: &[String], modifiers: &[String]) -> Vec<SemToken> {
    const MAX_TOKENS: usize = 200_000;
    let Some(a) = data.as_array() else { return Vec::new() };
    // Malformed data (a non-number item, a length not a multiple of five) would shift all tokens: drop it.
    let Some(nums) = a.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>() else { return Vec::new() };
    if nums.len() % 5 != 0 {
        return Vec::new();
    }
    let to_u32 = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    let (mut line, mut col) = (0usize, 0u32);
    let mut out = Vec::new();
    for t in nums.as_chunks::<5>().0.iter().take(MAX_TOKENS) {
        let dl = usize::try_from(t[0]).unwrap_or(usize::MAX);
        if dl > 0 {
            line = line.saturating_add(dl);
            col = to_u32(t[1]);
        } else {
            col = col.saturating_add(to_u32(t[1]));
        }
        if let Some(k) = usize::try_from(t[3]).ok().and_then(|i| legend.get(i)).filter(|k| !k.is_empty()) {
            out.push(SemToken { line, start: col, len: to_u32(t[2]), kind: k.clone(), mods: modifier_flags(t[4], modifiers) });
        }
    }
    out
}

/// One signature of a call: its label and, as a byte range of it, the parameter being typed.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    pub label: String,
    pub active: Option<std::ops::Range<usize>>,
}

/// A `textDocument/signatureHelp` answer: every overload of the call and the one shown (never past the end).
#[derive(Debug, Clone, PartialEq)]
pub struct SignatureHelp {
    pub signatures: Vec<Signature>,
    pub active: usize,
}

impl SignatureHelp {
    pub fn current(&self) -> &Signature {
        &self.signatures[self.active]
    }

    /// The overload `delta` places away, wrapping around at both ends.
    pub fn step(&mut self, delta: isize) {
        let n = self.signatures.len() as isize;
        self.active = (self.active as isize + delta).rem_euclid(n) as usize;
    }
}

/// Signature help → every signature with its active parameter in bold (`None` if there is none). A signature's own
/// `activeParameter` wins over the answer's; the server's `activeSignature` is the one shown first.
pub fn parse_signature(v: &Value) -> Option<SignatureHelp> {
    let shared_param = v["activeParameter"].as_u64();
    let signatures: Vec<Signature> = v["signatures"]
        .as_array()?
        .iter()
        .map(|sig| {
            let label = sig["label"].as_str()?.to_string();
            let param_ix = sig["activeParameter"].as_u64().or(shared_param).unwrap_or(0) as usize;
            let active = parameter_range(&label, sig["parameters"].as_array().and_then(|ps| ps.get(param_ix)));
            Some(Signature { label, active })
        })
        .collect::<Option<_>>()?;
    if signatures.is_empty() {
        return None;
    }
    let active = v["activeSignature"].as_u64().map_or(0, |a| a as usize);
    let active = if active < signatures.len() { active } else { 0 };
    Some(SignatureHelp { signatures, active })
}

/// Where a parameter sits in its signature's label (bytes): its label is either the text itself or UTF-16 offsets.
fn parameter_range(label: &str, param: Option<&Value>) -> Option<std::ops::Range<usize>> {
    match &param?["label"] {
        Value::String(s) => label.find(s.as_str()).map(|i| i..i + s.len()),
        Value::Array(a) if a.len() == 2 => {
            // UTF-16 boundaries → bytes.
            let (a16, b16) = (a[0].as_u64()? as usize, a[1].as_u64()? as usize);
            let to_byte = |u: usize| {
                let mut units = 0;
                label
                    .char_indices()
                    .find(|(_, c)| {
                        let hit = units >= u;
                        units += c.len_utf16();
                        hit
                    })
                    .map_or(label.len(), |(i, _)| i)
            };
            Some(to_byte(a16)..to_byte(b16))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn workspace_symbols_with_and_without_range() {
        let v = json!([
            { "name": "Buffer", "kind": 23, "containerName": "buffer", "location": { "uri": "file:///p/a.rs", "range": { "start": { "line": 4, "character": 11 }, "end": { "line": 4, "character": 17 } } } },
            { "name": "main", "kind": 12, "location": { "uri": "file:///p/b%20c.rs" } },
            { "kind": 12, "location": { "uri": "file:///p/x.rs" } }
        ]);
        let s = parse_workspace_symbols(&v);
        assert_eq!(s.len(), 2, "unnamed is skipped");
        assert_eq!((s[0].path.as_str(), s[0].line, s[0].col, s[0].container.as_str()), ("/p/a.rs", 4, 11, "buffer"));
        assert_eq!((s[1].path.as_str(), s[1].line), ("/p/b c.rs", 0));
    }

    #[test]
    fn snippets_expand_with_cursor() {
        assert_eq!(expand_snippet("println!(\"$1\")$0"), ("println!(\"\")".into(), Some(10)));
        assert_eq!(expand_snippet("fn ${1:name}(${2:args}) {\n\t$0\n}"), ("fn name(args) {\n\t\n}".into(), Some(3)));
        assert_eq!(expand_snippet("plain"), ("plain".into(), None));
        assert_eq!(expand_snippet("${1|a,b|}x"), ("ax".into(), Some(0)));
        assert_eq!(expand_snippet("a\\$b"), ("a$b".into(), None));
        let (text, stops) = parse_snippet("topla(${1:int a}, ${2:int b})$0");
        assert_eq!(text, "topla(int a, int b)");
        assert_eq!(stops, vec![(1, 6..11), (2, 13..18), (0, 19..19)]);
        let (text, stops) = parse_snippet("${1:outer ${2:inner}}");
        assert_eq!((text.as_str(), stops), ("outer inner", vec![(1, 0..11), (2, 6..11)]));
    }

    #[test]
    fn mirrored_stops_are_all_kept_and_take_the_placeholders_text() {
        assert_eq!(parse_snippet("${1:ad} = $1;$0"), ("ad = ad;".into(), vec![(1, 0..2), (1, 5..7), (0, 8..8)]));
        assert_eq!(parse_snippet("$1 ${1:ğü} ${1}"), ("ğü ğü ğü".into(), vec![(1, 0..2), (1, 3..5), (1, 6..8)]), "a mirror before its placeholder");
        assert_eq!(parse_snippet("$2$1 $2"), (" ".into(), vec![(1, 0..0), (2, 0..0), (2, 1..1)]), "empty mirrors, in text order per stop");
        assert_eq!(
            parse_snippet("${1:a ${2:b}} $1"),
            ("a b a b".into(), vec![(1, 0..3), (1, 4..7), (2, 2..3)]),
            "a mirror copies the nested text, not its stops"
        );
        assert_eq!(parse_snippet("${1|x,y|}-$1"), ("x-x".into(), vec![(1, 0..1), (1, 2..3)]), "a choice's first item");
        assert_eq!(parse_snippet("$0 $0"), (" ".into(), vec![(0, 0..0)]), "only the first $0");
    }

    #[test]
    fn snippet_variables_are_written_as_text_and_defaults_stand_in() {
        let vars = |name: &str| match name {
            "TM_FILENAME" => Some("şablon.rs".to_string()),
            "TM_SELECTED_TEXT" => Some(String::new()),
            "CLIPBOARD" => Some("a$1}b".to_string()),
            _ => None,
        };
        let with = |s: &str| parse_snippet_with(s, &vars);
        assert_eq!(with("// $TM_FILENAME: ${TM_FILENAME}"), ("// şablon.rs: şablon.rs".into(), vec![]));
        assert_eq!(with("[$CLIPBOARD]$0"), ("[a$1}b]".into(), vec![(0, 7..7)]), "a value is not snippet syntax");
        assert_eq!(with("${TM_SELECTED_TEXT:boş}"), ("boş".into(), vec![]), "an empty value gives way to the default");
        assert_eq!(with("${TM_FILENAME:yok}!"), ("şablon.rs!".into(), vec![]));
        assert_eq!(with("${1:${TM_SELECTED_TEXT:${2:iç}}}"), ("iç".into(), vec![(1, 0..2), (2, 0..2)]), "stops inside a default");
        assert_eq!(with("${TM_FILENAME:${1:x}} $1"), ("şablon.rs ".into(), vec![(1, 10..10)]), "a skipped default's stops are skipped");
        assert_eq!(with("echo $HOME ${HOME} ${HOME:ev}"), ("echo $HOME  ev".into(), vec![]), "unknown names");
        assert_eq!(with("${TM_FILENAME/(.*)/${1:/upcase}/}."), (".".into(), vec![]), "a transform writes nothing");
        assert_eq!(with("${TM_FILENAME/(.{3}).*/$1/g}.$1"), (".".into(), vec![(1, 1..1)]), "braces in the expression");
        assert_eq!(with("${TM_FILENAME:a\\${b} c"), ("şablon.rs c".into(), vec![]), "an escaped dollar opens nothing");
        assert_eq!(with("\\$TM_FILENAME $"), ("$TM_FILENAME $".into(), vec![]), "an escaped or lone `$` is text");
        assert_eq!(parse_snippet("${TM_FILENAME:ad} $TM_FILENAME"), ("ad $TM_FILENAME".into(), vec![]), "without variables");
    }

    #[test]
    fn word_suggestions_skip_the_typed_word_and_prefer_nearby() {
        let text = "uzakkelime\nmerhaba dünya\nmer| yakınkelime merhaba 42 a\n";
        let cursor = text.find('|').unwrap();
        let text = text.replace('|', "");
        let words: Vec<String> = buffer_words(&text, cursor, 100).into_iter().map(|w| w.label).collect();
        assert!(!words.contains(&"mer".to_string()), "the word being typed is not suggested: {words:?}");
        assert!(!words.contains(&"42".to_string()) && !words.contains(&"a".to_string()), "no numbers or single letters");
        assert_eq!(words.iter().filter(|w| *w == "merhaba").count(), 1, "no duplicates");
        let pos = |w: &str| words.iter().position(|x| x == w).unwrap();
        assert!(pos("yakınkelime") < pos("uzakkelime"), "nearby first: {words:?}");
        assert!(words.contains(&"dünya".to_string()), "Turkish letters are word characters");
        assert_eq!(buffer_words(&"kelime ".repeat(10), 0, 5).len(), 1);
        assert!(buffer_words("", 0, 10).is_empty());
        let copies: Vec<String> = buffer_words("uz = uz; uzun", 2, 10).into_iter().map(|w| w.label).collect();
        assert_eq!(copies, vec!["uzun"], "a copy of the word being typed elsewhere (a mirrored snippet stop) is no suggestion either");
    }

    #[test]
    fn parses_completion_and_locations() {
        let v = json!({ "isIncomplete": true, "items": [
            { "label": "push", "kind": 2, "detail": "fn(&mut self, T)", "insertTextFormat": 2,
              "textEdit": { "range": { "start": {"line": 1, "character": 4}, "end": {"line": 1, "character": 6} }, "newText": "push(${1:value})" } },
            { "label": "len" }
        ]});
        let (items, incomplete) = parse_completions(&v);
        assert!(incomplete);
        assert_eq!(items[0].insert, "push(value)");
        assert_eq!(items[0].cursor, Some(5));
        assert_eq!(items[0].range, Some(((1, 4), (1, 6))));
        assert_eq!(items[1].insert, "len");
        assert_eq!(items[1].doc, None);
        let (docs, _) = parse_completions(&json!([
            { "label": "a", "documentation": "düz metin" },
            { "label": "b", "documentation": { "kind": "markdown", "value": "```rust\nfn b()\n```\n**Kalın** açıklama" } },
            { "label": "c", "documentation": "  " },
        ]));
        assert_eq!(docs.iter().map(|d| d.doc.as_deref()).collect::<Vec<_>>(), [Some("düz metin"), Some("fn b()\nKalın açıklama"), None]);
        let locs = parse_locations(
            &json!([{ "targetUri": "file:///x/a.rs", "targetRange": {}, "targetSelectionRange": { "start": {"line": 3, "character": 7}, "end": {"line": 3, "character": 9} } }]),
        );
        assert_eq!(locs, vec![("/x/a.rs".to_string(), (3, 7))]);
        assert_eq!(hover_text(&json!({ "contents": { "kind": "markdown", "value": "```rust\nfn main()\n```\nDocs" } })).as_deref(), Some("fn main()\nDocs"));
        let md = "### function `topla`\n\n---\n\n→ `int`\n**Parameters**:\n- `int a`";
        assert_eq!(hover_text(&json!({ "contents": { "kind": "markdown", "value": md } })).as_deref(), Some("function topla\n\n→ int\nParameters:\n- int a"));
    }

    #[test]
    fn parses_edits_symbols_actions_signature() {
        let we = json!({ "documentChanges": [
            { "textDocument": { "uri": "file:///p/a.rs", "version": 3 }, "edits": [
                { "range": { "start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 6} }, "newText": "yeni" } ] },
            { "kind": "rename", "oldUri": "file:///p/b.rs", "newUri": "file:///p/c.rs" }
        ], "changes": { "file:///p/d.rs": [ { "range": { "start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 0} }, "newText": "x" } ] } });
        let (files, skipped) = parse_workspace_edit(&we);
        assert_eq!(skipped, 1);
        assert_eq!(files.len(), 2);
        assert!(files.iter().any(|(p, e)| p == "/p/a.rs" && e[0] == (((0, 3), (0, 6)), "yeni".to_string())));

        let syms = parse_symbols(&json!([{ "name": "Nokta", "kind": 23, "range": {}, "selectionRange": { "start": {"line": 4, "character": 7}, "end": {} },
            "children": [{ "name": "x", "kind": 8, "detail": "i32", "range": {}, "selectionRange": { "start": {"line": 5, "character": 4}, "end": {} } }] }]));
        assert_eq!(syms.iter().map(|s| (s.name.as_str(), s.depth, s.line)).collect::<Vec<_>>(), vec![("Nokta", 0, 4), ("x", 1, 5)]);
        assert_eq!(symbol_kind(23), "struct");

        let acts =
            parse_code_actions(&json!([{ "title": "Yeniden düzenle", "kind": "refactor" }, { "title": "Düzelt", "kind": "quickfix", "isPreferred": true }]));
        assert_eq!(acts[0].title, "Düzelt", "preferred first");

        let sig = parse_signature(&json!({ "signatures": [{ "label": "topla(a: i32, b: i32) -> i32", "parameters": [{ "label": [6, 12] }, { "label": "b: i32" }], "activeParameter": 1 }] })).unwrap();
        let current = sig.current();
        assert_eq!(&current.label[current.active.clone().unwrap()], "b: i32");
    }

    #[test]
    fn every_signature_is_kept_and_the_servers_choice_shown() {
        let v = json!({
            "signatures": [
                { "label": "f(a: u8)", "parameters": [{ "label": "a: u8" }] },
                { "label": "f(ğ: u8, b: u8)", "parameters": [{ "label": [2, 7] }, { "label": "b: u8" }], "activeParameter": 0 }
            ],
            "activeSignature": 1,
            "activeParameter": 1
        });
        let mut help = parse_signature(&v).unwrap();
        assert_eq!(help.active, 1);
        assert_eq!(&help.current().label[help.current().active.clone().unwrap()], "ğ: u8", "a signature's own parameter wins");
        help.step(1);
        assert_eq!((help.active, help.current().active.clone()), (0, None), "wraps; the shared parameter 1 is past its end");
        help.step(-1);
        assert_eq!(help.active, 1, "and back");
        let past = json!({ "signatures": [{ "label": "g()" }], "activeSignature": 5 });
        assert_eq!(parse_signature(&past).unwrap().active, 0, "a choice past the end is the first");
        assert_eq!(parse_signature(&json!({ "signatures": [] })), None);
        assert_eq!(parse_signature(&json!({ "signatures": [{ "label": "h()" }, {}] })), None, "a signature without a label");
        assert_eq!(parse_signature(&json!(null)), None);
    }

    #[test]
    fn hierarchy_results_become_locations() {
        let v = serde_json::json!([
            { "from": { "uri": "file:///a/b.rs", "selectionRange": { "start": { "line": 3, "character": 4 }, "end": { "line": 3, "character": 9 } }, "range": { "start": { "line": 1, "character": 0 } } }, "fromRanges": [] },
            { "from": { "uri": "http://x/y" } },
            { "from": { "uri": "file:///c.rs", "range": { "start": { "line": 7, "character": 1 } } } }
        ]);
        assert_eq!(parse_hierarchy(&v, Some("from")), vec![("/a/b.rs".to_string(), (3, 4)), ("/c.rs".to_string(), (7, 1))]);
        let direct = serde_json::json!([{ "uri": "file:///t.rs", "selectionRange": { "start": { "line": 0, "character": 2 } } }]);
        assert_eq!(parse_hierarchy(&direct, None), vec![("/t.rs".to_string(), (0, 2))]);
        assert!(parse_hierarchy(&serde_json::Value::Null, None).is_empty());
    }

    #[test]
    fn code_lenses_and_semantic_tokens_decode() {
        let v = serde_json::json!([
            { "range": { "start": { "line": 4, "character": 0 } }, "command": { "title": "3 references", "command": "x.showRefs" } },
            { "range": { "start": { "line": 9, "character": 0 } }, "data": { "id": 1 } },
            { "command": { "title": "no range" } }
        ]);
        let (lenses, unresolved) = parse_code_lenses(&v);
        assert_eq!((lenses.len(), unresolved.len()), (1, 1));
        assert_eq!((lenses[0].line, lenses[0].title.as_str()), (4, "3 references"));
        // Relative encoding: (0,2,3,k0) (0,5,2,k1) (2,1,4,k0)
        let data = serde_json::json!([0, 2, 3, 0, 0, 0, 5, 2, 1, 0, 2, 1, 4, 0, 0]);
        let legend = vec!["function".to_string(), "variable".to_string()];
        let t = decode_semantic_tokens(&data, &legend, &[]);
        assert_eq!(
            t,
            vec![
                SemToken { line: 0, start: 2, len: 3, kind: "function".into(), mods: 0 },
                SemToken { line: 0, start: 7, len: 2, kind: "variable".into(), mods: 0 },
                SemToken { line: 2, start: 1, len: 4, kind: "function".into(), mods: 0 },
            ]
        );
        assert!(decode_semantic_tokens(&serde_json::Value::Null, &legend, &[]).is_empty());
    }

    #[test]
    fn hostile_semantic_tokens_and_uri_remapping() {
        let legend = vec!["function".to_string()];
        let huge = serde_json::json!([0, 4294967295u64, 4294967295u64, 0, 0, 0, 4294967295u64, 1, 0, 0]);
        let t = decode_semantic_tokens(&huge, &legend, &[]);
        assert_eq!(t.len(), 2);
        assert_eq!(t[1].start, u32::MAX, "overflow saturates, no panic");
        assert!(decode_semantic_tokens(&serde_json::json!([0, 1, 2, 0]), &legend, &[]).is_empty(), "length is not a multiple of five");
        assert!(decode_semantic_tokens(&serde_json::json!([0, "x", 2, 0, 0]), &legend, &[]).is_empty(), "non-number item");
        assert!(decode_semantic_tokens(&serde_json::json!([0, 1, 2, 9, 0]), &legend, &[]).is_empty(), "type not in the legend");
        let edit = serde_json::json!({
            "changes": { "file:///a/old/x.ts": [], "file:///a/other.ts": [] },
            "documentChanges": [{ "textDocument": { "uri": "file:///a/old.ts", "version": 1 }, "edits": [] }]
        });
        let moved = remap_edit_uris(&edit, "/a/old", "/a/new");
        assert!(moved["changes"].get("file:///a/new/x.ts").is_some() && moved["changes"].get("file:///a/other.ts").is_some());
        let moved_file = remap_edit_uris(&edit, "/a/old.ts", "/a/new.ts");
        assert_eq!(moved_file["documentChanges"][0]["textDocument"]["uri"], "file:///a/new.ts");
    }

    fn diag_with(extra: Value) -> Diagnostic {
        let mut d =
            json!({ "range": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 5 } }, "message": "borrow of moved value: `s`" });
        d.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap_or_default());
        let (_, mut diags) = parse_diagnostics(&json!({ "uri": "file:///p/src/a.rs", "diagnostics": [d] })).unwrap();
        diags.remove(0)
    }

    fn related(uri: &str, line: u32, message: &str) -> Value {
        json!({ "location": { "uri": uri, "range": { "start": { "line": line, "character": 8 }, "end": { "line": line, "character": 9 } } }, "message": message })
    }

    #[test]
    fn diagnostics_keep_their_code_related_locations_and_rendered_output() {
        let d = diag_with(json!({
            "code": "E0382",
            "relatedInformation": [related("file:///p/src/a.rs", 1, "value moved here"), related("file:///p/src/b.rs", 11, "borrow later used here")],
            "data": { "rendered": "\u{1b}[1m\u{1b}[38;5;9merror[E0382]\u{1b}[0m: borrow of moved value\n  --> src/a.rs:3:5\n" },
        }));
        assert_eq!(d.code.as_deref(), Some("E0382"));
        assert_eq!(d.headline(), "E0382: borrow of moved value: `s`");
        assert_eq!(d.related.len(), 2);
        assert_eq!(d.related[1], Related { path: "/p/src/b.rs".into(), start: (11, 8), end: (11, 9), message: "borrow later used here".into() });
        assert_eq!(d.rendered.as_deref(), Some("error[E0382]: borrow of moved value\n  --> src/a.rs:3:5\n"), "colour codes removed");
        assert_eq!(d.full_text(Some("/p")), "error[E0382]: borrow of moved value\n  --> src/a.rs:3:5\n");
        assert_eq!(related_label(&d.related[0], "/p/src/a.rs", Some("/p")), "line 2: value moved here");
        assert_eq!(related_label(&d.related[1], "/p/src/a.rs", Some("/p")), "src/b.rs:12: borrow later used here");
        assert_eq!(related_label(&d.related[1], "/p/src/a.rs", Some("/elsewhere")), "/p/src/b.rs:12: borrow later used here", "absolute outside the root");
    }

    /// Without `rendered`, the copy is built from the parts.
    #[test]
    fn the_full_text_without_rendered_output_lists_related_locations() {
        let d = diag_with(json!({ "code": 382, "severity": 2, "relatedInformation": [related("file:///p/src/b.rs", 0, "here")] }));
        assert_eq!(d.code.as_deref(), Some("382"), "a numeric code is text");
        assert_eq!(d.full_text(Some("/p")), "warning[382]: borrow of moved value: `s`\n  --> src/b.rs:1:9: here");
        let plain = diag_with(json!({}));
        assert_eq!((plain.code.clone(), plain.related.len(), plain.rendered.clone()), (None, 0, None));
        assert_eq!(plain.full_text(None), "error: borrow of moved value: `s`");
        assert_eq!(plain.headline(), plain.message);
    }

    #[test]
    fn malformed_related_information_is_ignored_and_the_diagnostic_kept() {
        for bad in [json!(5), json!("x"), json!({}), json!([1, null, {}]), json!([{ "location": { "uri": "file:///a.rs" }, "message": "no range" }])] {
            let d = diag_with(json!({ "relatedInformation": bad, "code": { "value": 1 }, "data": { "rendered": 7 } }));
            assert_eq!((d.related.len(), d.code.clone(), d.rendered.clone()), (0, None, None), "{bad}");
            assert_eq!(d.message, "borrow of moved value: `s`");
        }
        // A location that is not a file is skipped; the others stay.
        let d = diag_with(
            json!({ "relatedInformation": [related("untitled:Untitled-1", 0, "x"), related("https://example.com/a.rs", 0, "y"), related("file:///p/c.rs", 0, "z")] }),
        );
        assert_eq!(d.related.iter().map(|r| r.message.as_str()).collect::<Vec<_>>(), ["z"]);
    }

    #[test]
    fn related_locations_and_rendered_output_are_bounded() {
        let many: Vec<Value> = (0..21).map(|i| related("file:///p/a.rs", i, &"ğ".repeat(5000))).collect();
        let d = diag_with(json!({ "relatedInformation": many, "data": { "rendered": "ş".repeat(MAX_RENDERED) } }));
        assert_eq!((d.related.len(), d.more_related), (MAX_RELATED, 1));
        assert!(d.related.iter().all(|r| r.message.chars().count() == MAX_RELATED_CHARS + 1 && r.message.ends_with('…')));
        let rendered = d.rendered.unwrap();
        assert!(rendered.len() <= MAX_RENDERED + '…'.len_utf8() && rendered.ends_with('…'), "{}", rendered.len());
    }

    #[test]
    fn terminal_escapes_are_removed() {
        assert_eq!(strip_ansi("\u{1b}[0m\u{1b}[1;31mhata\u{1b}[0m: ğ"), "hata: ğ");
        assert_eq!(strip_ansi("a\u{1b}]8;;file:///x\u{7}link\u{1b}]8;;\u{1b}\\b"), "alinkb", "hyperlinks (OSC) too");
        assert_eq!(strip_ansi("x\u{1b}"), "x", "a cut-off escape at the end");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    /// Found in review: a hostile line number, a flood of related entries and output that is nothing but escapes.
    #[test]
    fn hostile_related_information_is_bounded_and_never_overflows() {
        let d = diag_with(json!({ "severity": 1, "relatedInformation": [related("file:///p/src/a.rs", u32::MAX, "far away")] }));
        assert_eq!(related_label(&d.related[0], "/p/src/a.rs", None), "line 4294967295: far away", "no overflow");
        assert!(d.full_text(None).contains(":4294967295:9: far away"));
        let flood: Vec<Value> = (0..100_000).map(|i| if i % 2 == 0 { related("file:///p/a.rs", 1, "x") } else { json!({ "location": 5 }) }).collect();
        let d = diag_with(json!({ "relatedInformation": flood }));
        assert_eq!((d.related.len(), d.more_related), (MAX_RELATED, 50_000 - MAX_RELATED), "only valid entries are counted");
        for only_escapes in ["\u{1b}[0m\u{1b}[1m", "\u{1b}]8;;unterminated", "  \u{1b}[31m \n"] {
            assert_eq!(diag_with(json!({ "data": { "rendered": only_escapes } })).rendered, None, "{only_escapes:?}: the copy falls back to the parts");
        }
    }

    #[test]
    fn expansions_parse_and_are_bounded() {
        let v = json!({ "name": "vec", "expansion": "<[_]>::into_vec(box [1, 2])" });
        assert_eq!(parse_expansion(&v), Some(("vec".into(), "<[_]>::into_vec(box [1, 2])".into())));
        for bad in [
            Value::Null,
            json!({}),
            json!({ "name": "vec" }),
            json!({ "expansion": "x" }),
            json!({ "name": 5, "expansion": "x" }),
            json!({ "name": " ", "expansion": "x" }),
            json!([]),
        ] {
            assert_eq!(parse_expansion(&bad), None, "{bad}");
        }
        let big = "let ğ = 1;\n".repeat(MAX_EXPANSION / 10);
        let (_, text) = parse_expansion(&json!({ "name": "big", "expansion": big })).unwrap();
        assert!(text.len() <= MAX_EXPANSION + 20 && text.ends_with("let ğ = 1;\n// … (truncated)\n"), "{}", text.len());
        assert_eq!(expansion_file_name("vec"), "vec!.expansion.rs");
        assert_eq!(expansion_file_name("vec!"), "vec!.expansion.rs", "rust-analyzer 1.99 names it with the `!`");
        assert_eq!(expansion_file_name("tokio::main"), "tokio__main!.expansion.rs");
        assert_eq!(expansion_file_name("../x"), "___x!.expansion.rs");
        assert_eq!(expansion_file_name(""), "macro!.expansion.rs");
    }

    /// `experimental/parentModule` answers with a Location, Location[] or LocationLink[].
    #[test]
    fn parent_module_replies_in_every_shape() {
        let loc = json!({ "uri": "file:///p/src/lib.rs", "range": { "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 8 } } });
        let link = json!({ "targetUri": "file:///p/src/lib.rs", "targetRange": loc["range"], "targetSelectionRange": { "start": { "line": 3, "character": 4 }, "end": { "line": 3, "character": 7 } } });
        assert_eq!(parse_locations(&loc), vec![("/p/src/lib.rs".to_string(), (3, 0))]);
        assert_eq!(parse_locations(&json!([loc, loc])).len(), 2);
        assert_eq!(parse_locations(&json!([link])), vec![("/p/src/lib.rs".to_string(), (3, 4))]);
        assert!(parse_locations(&Value::Null).is_empty());
    }
}

#[cfg(test)]
mod symbol_order_tests {
    use super::*;
    use serde_json::json;

    fn at(line: u32, col: u32) -> Value {
        json!({ "start": {"line": line, "character": col}, "end": {"line": line, "character": col + 1} })
    }

    #[test]
    fn symbols_at_the_same_place_keep_their_order_and_a_parent_comes_before_its_child() {
        let item = |name: &str, line, col, children: Value| json!({ "name": name, "kind": 12, "range": at(line, col), "selectionRange": at(line, col), "children": children });
        // Same position, same depth: the order the server gave. A child at its parent's position follows it.
        let flat = parse_symbols(&json!([item("second", 3, 0, json!([])), item("first", 3, 0, json!([])), item("early", 1, 0, json!([]))]));
        assert_eq!(flat.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["early", "second", "first"]);
        let nested = parse_symbols(&json!([item("outer", 2, 4, json!([item("inner", 2, 4, json!([]))]))]));
        assert_eq!(nested.iter().map(|s| (s.name.as_str(), s.depth)).collect::<Vec<_>>(), [("outer", 0), ("inner", 1)]);
    }

    #[test]
    fn a_server_range_gives_the_last_line() {
        let v = json!([{ "name": "f", "kind": 12, "range": { "start": {"line": 1, "character": 0}, "end": {"line": 9, "character": 1} }, "selectionRange": at(1, 3) }]);
        let s = parse_symbols(&v);
        assert_eq!((s[0].line, s[0].end_line), (1, 9));
    }
}
