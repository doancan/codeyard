//! Emmet: expands an abbreviation to HTML/JSX or CSS. Output uses snippet syntax (`$1`, `$0`
//! tab stops, `\` escape); the editor places it with `expand_snippet_at`.

/// Expands the abbreviation. `jsx`: `className` instead of `class`. `None`: not a valid abbreviation.
pub fn expand_html(abbr: &str, jsx: bool) -> Option<String> {
    let abbr = abbr.trim();
    if abbr.is_empty() {
        return None;
    }
    if abbr == "!" || abbr == "html:5" {
        return Some("<!DOCTYPE html>\n<html lang=\"${1:en}\">\n<head>\n\t<meta charset=\"UTF-8\">\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\t<title>${2:Document}</title>\n</head>\n<body>\n\t$0\n</body>\n</html>".into());
    }
    let nodes = parse(abbr)?;
    let mut r = Renderer { stops: 0, jsx, indent: "\t".into(), wrap: None, misplaced: false, inserted: 0, layout: 0 };
    let mut out = String::new();
    for (k, n) in nodes.iter().enumerate() {
        if k > 0 {
            out.push('\n');
        }
        r.render(n, 0, None, None, &mut out);
    }
    // With no placeholders at all, the cursor goes to the end.
    out.push_str("$0");
    (out.len() <= MAX_OUTPUT).then_some(out)
}

/// Whether the abbreviation is only text (`{value}`): expanding it would write nothing new, and in a code file it is
/// an expression in braces, not an abbreviation.
pub fn is_plain_text(abbr: &str) -> bool {
    parse(abbr.trim()).is_some_and(|nodes| nodes.iter().all(Node::is_text_only))
}

fn parse(abbr: &str) -> Option<Vec<Node>> {
    let chars: Vec<char> = abbr.chars().collect();
    let mut p = Parser { c: &chars, i: 0, depth: 0, budget: MAX_NODES, exhausted: false, lines: None };
    let (nodes, _) = p.level(None)?;
    (p.i == chars.len() && !nodes.is_empty()).then_some(nodes)
}

/// Why an abbreviation cannot wrap the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrapError {
    /// Not a valid abbreviation.
    Invalid,
    /// The element chosen for the text cannot hold it (a void tag such as `img`).
    NoPlace,
    /// The result would exceed the output limit.
    TooLarge,
}

/// How many times the wrapped text may appear in the output (a `$#` in every node of a multiplied group).
const MAX_CONTENT_REPEAT: usize = 64;

/// Wraps `content` (lines separated by `\n`) with the abbreviation and returns plain text, nested with `indent`.
/// The text goes where `$#` stands in a text, attribute, id or class; without one, inside the deepest last element.
/// A bare `*` (`ul>li*`) repeats its element once per non-blank line, each copy holding its own line.
pub fn wrap_html(abbr: &str, content: &str, jsx: bool, indent: &str) -> Result<String, WrapError> {
    let abbr = abbr.trim();
    if abbr.is_empty() {
        return Err(WrapError::Invalid);
    }
    let mut whole: Vec<String> = content.lines().map(str::to_string).collect();
    while whole.last().is_some_and(|l| l.trim().is_empty()) {
        whole.pop();
    }
    let mut per_line: Vec<String> = content.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    if per_line.is_empty() {
        per_line.push(String::new());
    }
    let chars: Vec<char> = abbr.chars().collect();
    let mut p = Parser { c: &chars, i: 0, depth: 0, budget: MAX_NODES, exhausted: false, lines: Some(per_line.len()) };
    let parsed = p.level(None);
    if p.exhausted {
        return Err(WrapError::TooLarge);
    }
    let (mut nodes, _) = parsed.ok_or(WrapError::Invalid)?;
    if p.i != chars.len() || nodes.is_empty() {
        return Err(WrapError::Invalid);
    }
    if !nodes.iter().any(has_marker) {
        mark_target(&mut nodes);
    }
    let mut r = Renderer { stops: 0, jsx, indent: indent.into(), wrap: Some(Wrapped { whole, per_line }), misplaced: false, inserted: 0, layout: 0 };
    let mut out = String::new();
    for (k, n) in nodes.iter().enumerate() {
        if k > 0 {
            out.push('\n');
        }
        r.render(n, 0, None, None, &mut out);
    }
    if r.misplaced {
        return Err(WrapError::NoPlace);
    }
    let overhead = out.len().saturating_sub(r.inserted + r.layout);
    if overhead > MAX_OUTPUT || r.inserted > content.len().max(1).saturating_mul(MAX_CONTENT_REPEAT) {
        return Err(WrapError::TooLarge);
    }
    Ok(out)
}

/// Whether the node (or one below it) says where the wrapped text goes with `$#`.
fn has_marker(n: &Node) -> bool {
    let marked = |s: &String| s.contains("$#");
    n.text.iter().any(marked)
        || n.id.iter().any(marked)
        || n.classes.iter().any(marked)
        || n.attrs.iter().any(|(k, v)| k.contains("$#") || v.iter().any(marked))
        || n.children.iter().any(has_marker)
}

/// Marks the deepest last element, or every copy of a trailing group made by a bare `*`.
fn mark_target(nodes: &mut [Node]) {
    let Some(last) = nodes.len().checked_sub(1) else { return };
    let first = if nodes[last].line.is_some() { nodes.iter().rposition(|n| n.line.is_none()).map_or(0, |p| p + 1) } else { last };
    for n in &mut nodes[first..] {
        if n.children.is_empty() {
            n.target = true;
        } else {
            mark_target(&mut n.children);
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Node {
    name: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<(String, Option<String>)>,
    text: Option<String>,
    children: Vec<Node>,
    /// Index (1-based) and total of this copy of the `*n` multiplier; `$` is counted accordingly.
    index: Option<(usize, usize)>,
    /// Wrap only: the copy made by a bare `*` takes this line of the wrapped text.
    line: Option<usize>,
    /// Wrap only: the content goes inside this element (the deepest, last one).
    target: bool,
}

impl Node {
    /// `{text}` alone: no element, only text.
    fn is_text_only(&self) -> bool {
        self.name.is_none() && self.id.is_none() && self.classes.is_empty() && self.attrs.is_empty() && self.children.is_empty() && self.text.is_some()
    }
}

struct Parser<'a> {
    c: &'a [char],
    i: usize,
    depth: usize,
    /// Maximum number of nodes that can be produced (multiplier and child copies count towards this).
    budget: usize,
    /// The budget ran out (as opposed to a syntax error).
    exhausted: bool,
    /// Wrap only: number of lines a bare `*` repeats for (`ul>li*`). `None`: a bare `*` is invalid.
    lines: Option<usize>,
}

/// Node limit and output limit for what an abbreviation may produce (memory/CPU protection).
const MAX_NODES: usize = 2_000;
const MAX_OUTPUT: usize = 256 * 1024;

fn count(n: &Node) -> usize {
    1 + n.children.iter().map(count).sum::<usize>()
}

/// Whether this is a known HTML tag (avoids wrong expansion in code files such as JSX/PHP/Vue).
pub fn is_known_tag(name: &str) -> bool {
    const TAGS: &[&str] = &[
        "div",
        "span",
        "p",
        "a",
        "ul",
        "ol",
        "li",
        "img",
        "table",
        "tr",
        "td",
        "th",
        "form",
        "input",
        "button",
        "label",
        "select",
        "option",
        "section",
        "header",
        "footer",
        "nav",
        "main",
        "article",
        "aside",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "pre",
        "code",
        "em",
        "strong",
        "b",
        "i",
        "br",
        "hr",
        "textarea",
        "script",
        "style",
        "link",
        "meta",
        "title",
        "head",
        "body",
        "html",
        "thead",
        "tbody",
        "small",
        "figure",
        "figcaption",
        "video",
        "audio",
        "canvas",
        "svg",
        "iframe",
        "dl",
        "dt",
        "dd",
        "blockquote",
        "details",
        "summary",
    ];
    TAGS.contains(&name)
}

impl Parser<'_> {
    /// Takes `cost` nodes from the budget; `None` (or an overflowed cost) when they do not fit.
    fn spend(&mut self, cost: Option<usize>) -> Option<()> {
        match cost.and_then(|c| self.budget.checked_sub(c)) {
            Some(left) => {
                self.budget = left;
                Some(())
            }
            None => {
                self.exhausted = true;
                None
            }
        }
    }

    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    /// One level: siblings joined by `+`; `>` children; `^` climbs one level up.
    /// Returns: the nodes and the number of pending `^` to report to the caller (0: none).
    /// `close`: this level ends with `)`.
    fn level(&mut self, close: Option<char>) -> Option<(Vec<Node>, usize)> {
        self.depth += 1;
        if self.depth > 24 {
            return None;
        }
        let result = self.level_inner(close);
        self.depth -= 1;
        result
    }

    fn level_inner(&mut self, close: Option<char>) -> Option<(Vec<Node>, usize)> {
        let mut nodes: Vec<Node> = Vec::new();
        loop {
            let items = self.item()?;
            let start = nodes.len();
            nodes.extend(items);
            match self.peek() {
                Some('+') => self.i += 1,
                Some('>') => {
                    self.i += 1;
                    let (kids, up) = self.level(close)?;
                    let cost = kids.iter().map(count).sum::<usize>().checked_mul(nodes.len() - start);
                    self.spend(cost)?;
                    for node in &mut nodes[start..] {
                        node.children.extend(kids.clone());
                    }
                    match up {
                        0 => return Some((nodes, 0)),
                        // More climbing needed: hand off to the parent level.
                        n if n > 1 => return Some((nodes, n - 1)),
                        // Climbed exactly to this level: a sibling may follow (`+` is optional).
                        _ => match self.peek() {
                            None => return Some((nodes, 0)),
                            Some(c) if Some(c) == close => return Some((nodes, 0)),
                            Some('+') => self.i += 1,
                            Some(_) => {}
                        },
                    }
                }
                Some('^') => {
                    let mut n = 0;
                    while self.peek() == Some('^') {
                        self.i += 1;
                        n += 1;
                    }
                    return Some((nodes, n));
                }
                _ => return Some((nodes, 0)),
            }
        }
    }

    /// A single item or a `( … )` group, followed by `*n`. Returns the list of multiplier copies.
    fn item(&mut self) -> Option<Vec<Node>> {
        let mut base: Vec<Node> = if self.peek() == Some('(') {
            self.i += 1;
            let (inner, _) = self.level(Some(')'))?;
            if self.peek() != Some(')') {
                return None;
            }
            self.i += 1;
            inner
        } else {
            vec![self.element()?]
        };
        if self.peek() == Some('*') {
            self.i += 1;
            let start = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.i += 1;
            }
            let bare = self.i == start;
            let n: usize = match self.lines.filter(|_| bare) {
                Some(lines) => lines,
                None => self.c[start..self.i].iter().collect::<String>().parse().ok().filter(|n| (1..=200).contains(n))?,
            };
            let cost = base.iter().map(count).sum::<usize>().checked_mul(n);
            self.spend(cost)?;
            let copy = base.clone();
            base = Vec::new();
            for k in 1..=n {
                for mut node in copy.clone() {
                    node.index = Some((k, n));
                    node.line = self.lines.filter(|_| bare).map(|_| k - 1);
                    base.push(node);
                }
            }
        }
        Some(base)
    }

    fn word(&mut self) -> String {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '$' | '@')) {
            self.i += 1;
        }
        self.c[start..self.i].iter().collect()
    }

    fn element(&mut self) -> Option<Node> {
        self.spend(Some(1))?;
        let mut n = Node::default();
        let w = self.word();
        if !w.is_empty() {
            n.name = Some(w);
        }
        let mut any = n.name.is_some();
        loop {
            match self.peek() {
                Some('#') => {
                    self.i += 1;
                    let w = self.word();
                    if w.is_empty() {
                        return None;
                    }
                    n.id = Some(w);
                }
                Some('.') => {
                    self.i += 1;
                    let w = self.word();
                    if w.is_empty() {
                        return None;
                    }
                    n.classes.push(w);
                }
                Some('[') => {
                    self.i += 1;
                    self.attrs(&mut n)?;
                }
                Some('{') => {
                    self.i += 1;
                    let start = self.i;
                    let mut depth = 1;
                    while let Some(c) = self.peek() {
                        match c {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        self.i += 1;
                    }
                    if self.peek() != Some('}') {
                        return None;
                    }
                    n.text = Some(self.c[start..self.i].iter().collect());
                    self.i += 1;
                }
                _ => break,
            }
            any = true;
        }
        any.then_some(n)
    }

    /// Contents of `[a=b c="d e" f]`; the `]` is consumed.
    fn attrs(&mut self, n: &mut Node) -> Option<()> {
        loop {
            while self.peek() == Some(' ') {
                self.i += 1;
            }
            match self.peek()? {
                ']' => {
                    self.i += 1;
                    return Some(());
                }
                _ => {
                    let start = self.i;
                    while self.peek().is_some_and(|c| !matches!(c, '=' | ' ' | ']')) {
                        self.i += 1;
                    }
                    let name: String = self.c[start..self.i].iter().collect();
                    if name.is_empty() {
                        return None;
                    }
                    let value = if self.peek() == Some('=') {
                        self.i += 1;
                        Some(match self.peek()? {
                            q @ ('"' | '\'') => {
                                self.i += 1;
                                let s = self.i;
                                while self.peek()? != q {
                                    self.i += 1;
                                }
                                let v: String = self.c[s..self.i].iter().collect();
                                self.i += 1;
                                v
                            }
                            _ => {
                                let s = self.i;
                                while self.peek().is_some_and(|c| !matches!(c, ' ' | ']')) {
                                    self.i += 1;
                                }
                                self.c[s..self.i].iter().collect()
                            }
                        })
                    } else {
                        None
                    };
                    n.attrs.push((name, value));
                }
            }
        }
    }
}

const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
const INLINE: [&str; 25] = [
    "a", "abbr", "acronym", "b", "bdo", "big", "br", "button", "cite", "code", "dfn", "em", "i", "img", "input", "kbd", "label", "map", "object", "q", "samp",
    "select", "small", "span", "strong",
];

struct Renderer {
    stops: usize,
    jsx: bool,
    /// One nesting level: a tab in snippets, the file's indent unit when wrapping.
    indent: String,
    /// `Some` when wrapping: the output is plain text (no tab stops, no snippet escapes).
    wrap: Option<Wrapped>,
    /// Wrap only: the element chosen for the content cannot hold it (a void tag).
    misplaced: bool,
    /// Wrap only: bytes of content written, for the output limit.
    inserted: usize,
    /// Wrap only: bytes of line breaks and indentation placed around the content lines (not counted as template output).
    layout: usize,
}

/// The text being wrapped: all of it, and one entry per non-blank line for a bare `*`.
struct Wrapped {
    whole: Vec<String>,
    per_line: Vec<String>,
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '$' | '}' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `$` (and `$$` padding) → sequence number; `escape` is applied afterwards for escaped fields.
fn number(s: &str, idx: Option<(usize, usize)>) -> String {
    let Some((k, _)) = idx else { return s.to_string() };
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' {
            let mut j = i;
            while j < chars.len() && chars[j] == '$' {
                j += 1;
            }
            out.push_str(&format!("{k:0width$}", width = j - i));
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

impl Renderer {
    fn stop(&mut self) -> String {
        if self.wrap.is_some() {
            return String::new();
        }
        self.stops += 1;
        format!("${}", self.stops)
    }

    fn esc(&self, s: &str) -> String {
        if self.wrap.is_some() { s.to_string() } else { escape(s) }
    }

    fn attr(&self, k: &str, v: &str) -> String {
        format!(" {}=\"{}\"", self.esc(k), self.esc(v))
    }

    /// The wrapped text a node receives: its own line inside a bare `*`, otherwise all of it.
    fn content(&self, line: Option<usize>) -> &[String] {
        match (&self.wrap, line) {
            (Some(w), Some(k)) => w.per_line.get(k..=k).unwrap_or_default(),
            (Some(w), None) => &w.whole,
            (None, _) => &[],
        }
    }

    /// A field's value with `$` numbered and, when wrapping, `$#` replaced by the content; not yet escaped.
    fn fill(&mut self, s: &str, idx: Option<(usize, usize)>, line: Option<usize>) -> String {
        if self.wrap.is_none() || !s.contains("$#") {
            return number(s, idx);
        }
        let content = self.content(line).join("\n");
        self.inserted += content.len() * s.matches("$#").count();
        s.split("$#").map(|piece| number(piece, idx)).collect::<Vec<_>>().join(&content)
    }

    fn render(&mut self, n: &Node, level: usize, inherited_line: Option<usize>, parent: Option<&str>, out: &mut String) {
        let idx = n.index;
        let line = n.line.or(inherited_line);
        // `{text}` alone is plain text, not an element.
        if n.is_text_only() {
            self.misplaced |= n.target;
            let value = self.fill(n.text.as_deref().unwrap_or_default(), idx, line);
            out.push_str(&self.indent.repeat(level));
            out.push_str(&self.esc(&value));
            return;
        }
        let name = match &n.name {
            Some(w) => number(w, idx),
            None => match parent {
                Some("ul" | "ol") => "li".into(),
                Some("table" | "tbody" | "thead") => "tr".into(),
                Some("tr") => "td".into(),
                Some("select") => "option".into(),
                Some(p) if INLINE.contains(&p) => "span".into(),
                _ => "div".into(),
            },
        };
        let name = self.esc(&name);
        let mut open = format!("<{name}");
        if let Some(id) = &n.id {
            let value = self.fill(id, idx, line);
            open.push_str(&self.attr("id", &value));
        }
        if !n.classes.is_empty() {
            let classes: Vec<String> = n.classes.iter().map(|c| self.fill(c, idx, line)).collect();
            open.push_str(&self.attr(if self.jsx { "className" } else { "class" }, &classes.join(" ")));
        }
        let mut given: Vec<&str> = Vec::new();
        for (k, v) in &n.attrs {
            given.push(k);
            match v {
                Some(v) => {
                    let value = self.fill(v, idx, line);
                    open.push_str(&self.attr(k, &value));
                }
                None => {
                    let stop = self.stop();
                    open.push_str(&self.attr(k, &stop));
                }
            }
        }
        // Default attributes of the tag (empty placeholder if the user gave none).
        let defaults: &[(&str, &str)] = match name.as_str() {
            "a" => &[("href", "")],
            "img" => &[("src", ""), ("alt", "")],
            "link" => &[("rel", "stylesheet"), ("href", "")],
            "script" => &[],
            "input" => &[("type", "text")],
            "form" => &[("action", "")],
            "label" => &[("for", "")],
            _ => &[],
        };
        for (k, v) in defaults {
            if !given.contains(k) {
                if v.is_empty() {
                    open.push_str(&format!(" {k}=\"{}\"", self.stop()));
                } else {
                    open.push_str(&format!(" {k}=\"{v}\""));
                }
            }
        }
        open.push('>');
        let pad = self.indent.repeat(level);
        let text = n.text.as_deref().map(|t| {
            let value = self.fill(t, idx, line);
            self.esc(&value)
        });
        if VOID.contains(&name.as_str()) {
            self.misplaced |= n.target;
            out.push_str(&pad);
            out.push_str(&open);
            return;
        }
        let close = format!("</{name}>");
        out.push_str(&pad);
        if n.children.is_empty() {
            let lines: Vec<String> = if n.target { self.content(line).to_vec() } else { Vec::new() };
            self.inserted += lines.iter().map(String::len).sum::<usize>();
            out.push_str(&open);
            let has_text = text.is_some();
            out.push_str(&text.unwrap_or_default());
            match lines.as_slice() {
                [] if !has_text => out.push_str(&self.stop()),
                [] => {}
                [only] => out.push_str(only),
                many => {
                    let inner = self.indent.repeat(level + 1);
                    for l in many.iter() {
                        out.push('\n');
                        self.layout += 1;
                        if !l.is_empty() {
                            out.push_str(&inner);
                            out.push_str(l);
                            self.layout += inner.len();
                        }
                    }
                    out.push('\n');
                    out.push_str(&pad);
                }
            }
            out.push_str(&close);
            return;
        }
        // With children: they go on subsequent lines.
        out.push_str(&open);
        if let Some(t) = &text {
            out.push_str(t);
        }
        for child in &n.children {
            out.push('\n');
            self.render(child, level + 1, line, Some(&name), out);
        }
        out.push('\n');
        out.push_str(&pad);
        out.push_str(&close);
    }
}

// --- CSS ---

const CSS: &[(&str, &str)] = &[
    ("m", "margin"),
    ("mt", "margin-top"),
    ("mr", "margin-right"),
    ("mb", "margin-bottom"),
    ("ml", "margin-left"),
    ("p", "padding"),
    ("pt", "padding-top"),
    ("pr", "padding-right"),
    ("pb", "padding-bottom"),
    ("pl", "padding-left"),
    ("w", "width"),
    ("h", "height"),
    ("maw", "max-width"),
    ("mah", "max-height"),
    ("miw", "min-width"),
    ("mih", "min-height"),
    ("t", "top"),
    ("r", "right"),
    ("b", "bottom"),
    ("l", "left"),
    ("z", "z-index"),
    ("fz", "font-size"),
    ("fw", "font-weight"),
    ("lh", "line-height"),
    ("ta", "text-align"),
    ("td", "text-decoration"),
    ("bd", "border"),
    ("bdrs", "border-radius"),
    ("bg", "background"),
    ("bgc", "background-color"),
    ("c", "color"),
    ("d", "display"),
    ("pos", "position"),
    ("op", "opacity"),
    ("ov", "overflow"),
    ("fl", "float"),
    ("cur", "cursor"),
    ("jc", "justify-content"),
    ("ai", "align-items"),
    ("fd", "flex-direction"),
    ("fx", "flex"),
    ("gap", "gap"),
];

/// Keyword abbreviations (`df` → `display: flex`).
const CSS_KEYWORDS: &[(&str, &str)] = &[
    ("dn", "display: none"),
    ("db", "display: block"),
    ("dib", "display: inline-block"),
    ("di", "display: inline"),
    ("df", "display: flex"),
    ("dg", "display: grid"),
    ("posa", "position: absolute"),
    ("posr", "position: relative"),
    ("posf", "position: fixed"),
    ("poss", "position: sticky"),
    ("fwb", "font-weight: bold"),
    ("tac", "text-align: center"),
    ("tal", "text-align: left"),
    ("tar", "text-align: right"),
    ("jcc", "justify-content: center"),
    ("aic", "align-items: center"),
    ("jcsb", "justify-content: space-between"),
    ("fdc", "flex-direction: column"),
    ("curp", "cursor: pointer"),
    ("ovh", "overflow: hidden"),
    ("tdn", "text-decoration: none"),
    ("bxz", "box-sizing: border-box"),
];

/// CSS abbreviation: `m10` → `margin: 10px;`, `w50p` → `width: 50%;`, `df` → `display: flex;`.
pub fn expand_css(abbr: &str) -> Option<String> {
    let abbr = abbr.trim();
    if abbr.is_empty() || abbr.contains(' ') {
        return None;
    }
    if let Some((_, v)) = CSS_KEYWORDS.iter().find(|(k, _)| *k == abbr) {
        return Some(format!("{v};$0"));
    }
    // Property abbreviation + value(s): "m10-20" → "margin: 10px 20px"
    let split = abbr.find(|c: char| c.is_ascii_digit() || c == '-' || c == '.').unwrap_or(abbr.len());
    let (key, rest) = abbr.split_at(split);
    let (_, prop) = CSS.iter().find(|(k, _)| *k == key)?;
    if rest.is_empty() {
        return Some(format!("{prop}: $1;$0"));
    }
    let unitless = matches!(*prop, "font-weight" | "z-index" | "opacity" | "flex" | "line-height");
    let values: Option<Vec<String>> = rest
        .split('-')
        .map(|v| {
            let (num, unit) = v.split_at(v.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(v.len()));
            if num.is_empty() {
                return None;
            }
            Some(match unit {
                "" if unitless || num == "0" => num.to_string(),
                "" => format!("{num}px"),
                "p" => format!("{num}%"),
                "e" => format!("{num}em"),
                "r" => format!("{num}rem"),
                "x" => format!("{num}ex"),
                u => format!("{num}{u}"),
            })
        })
        .collect();
    Some(format!("{prop}: {};$0", values?.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(a: &str) -> String {
        expand_html(a, false).unwrap()
    }

    #[test]
    fn simple_elements_attributes_and_text() {
        assert_eq!(h("div"), "<div>$1</div>$0");
        assert_eq!(h("p.intro#top{Hello}"), "<p id=\"top\" class=\"intro\">Hello</p>$0");
        assert_eq!(h(".box"), "<div class=\"box\">$1</div>$0");
        assert_eq!(h("a[href=https://x.y title=\"a b\"]{go}"), "<a href=\"https://x.y\" title=\"a b\">go</a>$0");
        assert_eq!(h("a"), "<a href=\"$1\">$2</a>$0", "default href placeholder");
        assert_eq!(h("img"), "<img src=\"$1\" alt=\"$2\">$0");
        assert_eq!(h("br"), "<br>$0");
        assert_eq!(h("input[type=email]"), "<input type=\"email\">$0");
        assert_eq!(h("a.btn.big"), "<a class=\"btn big\" href=\"$1\">$2</a>$0");
    }

    #[test]
    fn nesting_siblings_climbing_and_groups() {
        assert_eq!(h("ul>li"), "<ul>\n\t<li>$1</li>\n</ul>$0");
        assert_eq!(h("div+p"), "<div>$1</div>\n<p>$2</p>$0");
        assert_eq!(h("div>p^span"), "<div>\n\t<p>$1</p>\n</div>\n<span>$2</span>$0");
        assert_eq!(h("div>(h1+p)+footer"), "<div>\n\t<h1>$1</h1>\n\t<p>$2</p>\n\t<footer>$3</footer>\n</div>$0");
        assert_eq!(h("table>tr>td"), "<table>\n\t<tr>\n\t\t<td>$1</td>\n\t</tr>\n</table>$0");
        assert_eq!(h("ul>.item"), "<ul>\n\t<li class=\"item\">$1</li>\n</ul>$0", "implicit li under ul");
        assert_eq!(h("span>.x"), "<span>\n\t<span class=\"x\">$1</span>\n</span>$0", "implicit span under an inline element");
    }

    #[test]
    fn multiplication_and_numbering() {
        assert_eq!(h("li{item $}*2"), "<li>item 1</li>\n<li>item 2</li>$0");
        assert_eq!(h("ul>li.row$*3"), "<ul>\n\t<li class=\"row1\">$1</li>\n\t<li class=\"row2\">$2</li>\n\t<li class=\"row3\">$3</li>\n</ul>$0");
        assert_eq!(h("p{$$}*2"), "<p>01</p>\n<p>02</p>$0");
        assert_eq!(h("(p+span)*2").matches("<p>").count(), 2);
        assert!(expand_html("li*0", false).is_none() && expand_html("li*999", false).is_none());
    }

    #[test]
    fn doctype_jsx_and_invalid_input() {
        assert!(h("!").starts_with("<!DOCTYPE html>") && h("!").contains("${1:en}"));
        assert_eq!(expand_html(".a", true).unwrap(), "<div className=\"a\">$1</div>$0");
        for bad in ["", "div>", ">div", "div[", "(div", "div)", "div{x", "#", ".", "div*", "a b"] {
            assert!(expand_html(bad, false).is_none() || bad == "div>" && false, "{bad:?} → {:?}", expand_html(bad, false));
        }
    }

    #[test]
    fn text_is_escaped_for_snippets() {
        assert_eq!(h("p{cost $5}"), "<p>cost \\$5</p>$0");
        assert_eq!(h("p{a\\b}"), "<p>a\\\\b</p>$0");
    }

    #[test]
    fn css_abbreviations() {
        assert_eq!(expand_css("m10").unwrap(), "margin: 10px;$0");
        assert_eq!(expand_css("m10-20").unwrap(), "margin: 10px 20px;$0");
        assert_eq!(expand_css("w50p").unwrap(), "width: 50%;$0");
        assert_eq!(expand_css("fz1.5r").unwrap(), "font-size: 1.5rem;$0");
        assert_eq!(expand_css("fw700").unwrap(), "font-weight: 700;$0");
        assert_eq!(expand_css("m0").unwrap(), "margin: 0;$0");
        assert_eq!(expand_css("df").unwrap(), "display: flex;$0");
        assert_eq!(expand_css("c").unwrap(), "color: $1;$0");
        assert!(expand_css("zzz10").is_none() && expand_css("").is_none() && expand_css("m x").is_none());
    }

    #[test]
    fn fuzz_never_panics() {
        let alphabet: Vec<char> = "ab.#>+^*()[]{}=\"' $-1".chars().collect();
        let mut seed = 0x9e3779b97f4a7c15u64;
        for _ in 0..4000 {
            let mut s = String::new();
            for _ in 0..(seed % 14) {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                s.push(alphabet[(seed >> 33) as usize % alphabet.len()]);
            }
            let _ = expand_html(&s, false);
            let _ = expand_css(&s);
            let _ = wrap_html(&s, "x\ny", false, "\t");
        }
    }

    #[test]
    fn blow_up_abbreviations_are_refused_quickly() {
        let t = std::time::Instant::now();
        for bad in [
            "div*200>div*200>div*200",
            "((a*200)*200)*200",
            "div*200>div*200>div*200>div*200",
            "(a*50)*50",
            "a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a>a",
        ] {
            assert!(expand_html(bad, false).is_none(), "{bad}");
        }
        // A reasonable size still works.
        assert!(expand_html("ul>li*20>a", false).is_some());
        assert!(t.elapsed().as_millis() < 500 * u128::from(crate::test_sshd::timeout_scale()), "{:?}", t.elapsed());
    }

    #[test]
    fn names_are_escaped_and_known_tags_listed() {
        assert!(!expand_html("x[a$b=1]", false).unwrap().contains("a$b"), "$ in an attribute name is escaped");
        assert!(is_known_tag("div") && !is_known_tag("this") && !is_known_tag("console") && !is_known_tag("props"));
    }
    fn wrap(abbr: &str, content: &str) -> Result<String, WrapError> {
        wrap_html(abbr, content, false, "  ")
    }

    #[test]
    fn wrap_puts_the_text_in_the_deepest_last_element() {
        assert_eq!(wrap("div", "hi").unwrap(), "<div>hi</div>");
        assert_eq!(wrap("div>p", "hi").unwrap(), "<div>\n  <p>hi</p>\n</div>");
        assert_eq!(wrap("h1+p.note", "hi").unwrap(), "<h1></h1>\n<p class=\"note\">hi</p>");
        assert_eq!(wrap("a", "x").unwrap(), "<a href=\"\">x</a>");
        assert_eq!(wrap("p{Note: }", "x").unwrap(), "<p>Note: x</p>");
        assert_eq!(wrap("div>{hi}", "x"), Err(WrapError::NoPlace));
    }

    #[test]
    fn wrap_places_the_text_at_the_marker() {
        assert_eq!(wrap("a[href=$#]{$#}", "https://x.y").unwrap(), "<a href=\"https://x.y\">https://x.y</a>");
        assert_eq!(wrap("div>p{$#}+p.last", "hi").unwrap(), "<div>\n  <p>hi</p>\n  <p class=\"last\"></p>\n</div>");
        assert_eq!(wrap("p[title=$#]", "a").unwrap(), "<p title=\"a\"></p>");
        assert_eq!(
            wrap("ul>li[title=$#]*>{$#}+img[alt=$#]", "a\nb").unwrap(),
            "<ul>\n  <li title=\"a\">\n    a\n    <img alt=\"a\" src=\"\">\n  </li>\n  <li title=\"b\">\n    b\n    <img alt=\"b\" src=\"\">\n  </li>\n</ul>"
        );
    }

    #[test]
    fn wrap_keeps_text_literal() {
        assert_eq!(wrap("p", "a $1 ${2:x} \\ }").unwrap(), "<p>a $1 ${2:x} \\ }</p>");
        assert_eq!(wrap("p.c$*2>b", "$#").unwrap(), "<p class=\"c1\">\n  <b></b>\n</p>\n<p class=\"c2\">\n  <b>$#</b>\n</p>");
    }

    #[test]
    fn wrap_lays_out_many_lines_inside_the_element() {
        assert_eq!(wrap("div", "a\n\n  b\n\n").unwrap(), "<div>\n  a\n\n    b\n</div>");
        assert_eq!(wrap("ul>li", "a\nb").unwrap(), "<ul>\n  <li>\n    a\n    b\n  </li>\n</ul>");
    }

    #[test]
    fn wrap_repeats_for_each_line_on_a_bare_star() {
        assert_eq!(wrap("ul>li*", "a\n  \nb\r\nc").unwrap(), "<ul>\n  <li>a</li>\n  <li>b</li>\n  <li>c</li>\n</ul>");
        assert_eq!(
            wrap("ul>li.item$*>a[href=#$#]{$#}", "x\ny").unwrap(),
            "<ul>\n  <li class=\"item1\">\n    <a href=\"#x\">x</a>\n  </li>\n  <li class=\"item2\">\n    <a href=\"#y\">y</a>\n  </li>\n</ul>"
        );
        assert_eq!(wrap("li*", "").unwrap(), "<li></li>");
        // An explicit count is not a per-line repeat: the text goes in the last copy only.
        assert_eq!(wrap("li*2", "a").unwrap(), "<li></li>\n<li>a</li>");
    }

    #[test]
    fn wrap_handles_unicode() {
        assert_eq!(wrap("p.ğ", "Çalışma İş 日本語 😀").unwrap(), "<p class=\"ğ\">Çalışma İş 日本語 😀</p>");
        assert_eq!(wrap("ul>li*", "şeker\nçay").unwrap(), "<ul>\n  <li>şeker</li>\n  <li>çay</li>\n</ul>");
    }

    #[test]
    fn wrap_uses_the_given_indent_and_jsx() {
        assert_eq!(wrap_html("div>p", "a\nb", true, "\t").unwrap(), "<div>\n\t<p>\n\t\ta\n\t\tb\n\t</p>\n</div>");
        assert_eq!(wrap_html("p.x", "a", true, "\t").unwrap(), "<p className=\"x\">a</p>");
    }

    #[test]
    fn wrap_refuses_what_it_cannot_do() {
        for bad in ["", "  ", "div>", "div[", ">p", "div{x", "(div", "div)", "!", "a+", "*", "div*0"] {
            assert_eq!(wrap(bad, "x"), Err(WrapError::Invalid), "{bad:?}");
        }
        assert_eq!(wrap("img", "x"), Err(WrapError::NoPlace));
        assert_eq!(wrap("div>br", "x"), Err(WrapError::NoPlace));
        assert_eq!(wrap("div*200>div*200>div*200", "x"), Err(WrapError::TooLarge));
        assert_eq!(wrap("li*", &"x\n".repeat(3000)), Err(WrapError::TooLarge));
        assert_eq!(wrap(&("p{$#}+".repeat(500) + "p"), &"x".repeat(1000)), Err(WrapError::TooLarge));
        // Indentation and line breaks around a long text are not the abbreviation's output.
        assert!(wrap_html("div>div>div>p", &"x\n".repeat(100_000), false, "        ").is_ok());
        // The marker is what places the text, so a void element is fine then.
        assert_eq!(wrap("img[alt=$#]", "x").unwrap(), "<img alt=\"x\" src=\"\">");
    }

    #[test]
    fn a_bare_star_is_still_invalid_when_expanding() {
        assert!(expand_html("ul>li*", false).is_none());
    }

    #[test]
    fn only_text_abbreviations_are_plain_text() {
        for text in ["{x}", "{hello world}", "{a}+{b}", "{x}*3", "{ışık}"] {
            assert!(is_plain_text(text), "{text}");
        }
        for abbr in ["p{hello}", "a{click}", "ul>{x}", "ul>li{x}*3", "div", ".a{x}", "{a}+p", "!"] {
            assert!(!is_plain_text(abbr), "{abbr}");
            assert!(expand_html(abbr, false).is_some(), "{abbr}");
        }
        assert!(!is_plain_text(""));
        assert!(!is_plain_text("{unclosed"));
        assert_eq!(expand_html("{x}", true).as_deref(), Some("x$0"));
    }
}
