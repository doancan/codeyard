//! Read-only views of what rust-analyzer returns as text (HIR, MIR, the syntax tree, the server report, `rustc --explain`):
//! each becomes a Markdown document that opens in the preview, so nothing can be typed into it.

use crate::i18n::tf;

/// Most characters shown from one answer. A syntax tree of a big file is megabytes of JSON; the view keeps the start.
pub const MAX_VIEW_CHARS: usize = 400_000;

/// `text` as a fenced block that the text itself cannot close: the fence is longer than any run of backticks inside it.
pub fn fenced(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}text\n{}\n{fence}\n", text.trim_end_matches('\n'))
}

/// The text cut to `MAX_VIEW_CHARS`, with a last line saying so.
fn clipped(text: &str) -> String {
    match text.char_indices().nth(MAX_VIEW_CHARS) {
        Some((end, _)) => format!("{}\n{}", &text[..end], tf("… (cut after {} characters)", &[&MAX_VIEW_CHARS])),
        None => text.to_string(),
    }
}

/// A document with a title and the text of one answer.
pub fn text_document(title: &str, text: &str) -> String {
    format!("# {}\n\n{}", title.replace('\n', " "), fenced(&clipped(text)))
}

/// A document with a title and Markdown the caller already wrote (the compiler's explanation of an error code).
pub fn markdown_document(title: &str, markdown: &str) -> String {
    format!("# {}\n\n{}\n", title.replace('\n', " "), clipped(markdown).trim_end())
}

/// rust-analyzer's syntax tree (a JSON tree of nodes and tokens with offsets) as the indented listing people read:
/// `KIND@start..end` per node, with the token's text after it. `None` when `answer` is not that JSON (an older server sends
/// the listing itself, which is shown as it is).
pub fn syntax_tree_listing(answer: &str, source: &str) -> Option<String> {
    let tree: serde_json::Value = serde_json::from_str(answer).ok()?;
    tree["kind"].as_str()?;
    let mut out = String::new();
    list_node(&tree, source, 0, &mut out);
    Some(out)
}

fn list_node(node: &serde_json::Value, source: &str, depth: usize, out: &mut String) {
    // Past the cap the listing is cut anyway (`MAX_VIEW_CHARS`); stop reading the tree.
    if out.len() > MAX_VIEW_CHARS * 4 {
        return;
    }
    let offset = |key: &str| node[key][0].as_u64().map(|n| n as usize);
    let (Some(kind), Some(start), Some(end)) = (node["kind"].as_str(), offset("start"), offset("end")) else { return };
    out.push_str(&format!("{}{kind}@{start}..{end}", "  ".repeat(depth)));
    if node["type"] == "Token"
        && let Some(text) = source.get(start..end)
    {
        out.push_str(&format!(" {text:?}"));
    }
    out.push('\n');
    for child in node["children"].as_array().map(Vec::as_slice).unwrap_or_default() {
        list_node(child, source, depth + 1, out);
    }
}

/// Deepest nesting of the memory layout listing; rust-analyzer's own tree is shallower, a hostile answer is cut here.
const MAX_LAYOUT_DEPTH: usize = 64;

/// rust-analyzer's recursive memory layout (a flat list of nodes, camelCase as it sends them, that name their children by position) as an indented
/// listing: `name: type`, then its size, alignment and offset in bytes. `None` when `answer` is not that shape or empty.
pub fn memory_layout_listing(answer: &serde_json::Value) -> Option<String> {
    let nodes = answer["nodes"].as_array().filter(|n| !n.is_empty())?;
    let mut out = String::new();
    list_layout(nodes, 0, 0, &mut out);
    Some(out)
}

fn list_layout(nodes: &[serde_json::Value], index: usize, depth: usize, out: &mut String) {
    if depth > MAX_LAYOUT_DEPTH || out.len() > MAX_VIEW_CHARS * 4 {
        return;
    }
    let Some(node) = nodes.get(index) else { return };
    let number = |key: &str| node[key].as_u64().unwrap_or(0);
    let (name, type_name) = (node["itemName"].as_str().unwrap_or(""), node["typename"].as_str().unwrap_or(""));
    let facts = tf("{} bytes, alignment {}, offset {}", &[&number("size"), &number("alignment"), &number("offset")]);
    out.push_str(&format!("{}{name}: {type_name}  ({facts})\n", "  ".repeat(depth)));
    // Children always come after their parent: an answer that points backwards would loop.
    let (start, len) = (node["childrenStart"].as_u64(), number("childrenLen") as usize);
    if let Some(start) = start.map(|s| s as usize).filter(|&s| s > index) {
        for child in start..start.saturating_add(len).min(nodes.len()) {
            list_layout(nodes, child, depth + 1, out);
        }
    }
}

/// The scratch file name for a view: `HIR of lib.rs.md`; the file name keeps a path out of it.
pub fn view_file_name(what: &str, file: &str) -> String {
    let file = file.rsplit(['/', '\\']).next().unwrap_or(file);
    format!("{what} of {file}.md")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fence_cannot_be_closed_by_the_text() {
        assert_eq!(fenced("fn a() {}\n"), "```text\nfn a() {}\n```\n");
        let tricky = "a\n```\nb\n`````\nc";
        let out = fenced(tricky);
        assert!(out.starts_with("``````text\n") && out.ends_with("\n``````\n"), "{out}");
        assert_eq!(fenced(""), "```text\n\n```\n");
    }

    #[test]
    fn a_huge_answer_is_cut_on_a_character_boundary_and_says_so() {
        let text = "ğ".repeat(MAX_VIEW_CHARS + 10);
        let doc = text_document("HIR of lib.rs", &text);
        assert!(doc.starts_with("# HIR of lib.rs\n\n```text\n"));
        assert!(doc.contains("… (cut after 400000 characters)"));
        assert!(doc.chars().count() < MAX_VIEW_CHARS + 200);
        let whole = text_document("T", "short");
        assert!(!whole.contains("cut after"));
    }

    #[test]
    fn file_names_of_views_have_no_path() {
        assert_eq!(view_file_name("HIR", "/w/crates/a/src/lib.rs"), "HIR of lib.rs.md");
        assert_eq!(view_file_name("MIR", "C:\\w\\src\\main.rs"), "MIR of main.rs.md");
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/testdata/rust-analyzer/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn the_real_syntax_tree_is_listed_with_token_text() {
        let answer: String = serde_json::from_str(&fixture("syntax-tree.json")).unwrap();
        let listing = syntax_tree_listing(&answer, &fixture("syntax-tree-source.rs")).unwrap();
        let head: Vec<&str> = listing.lines().take(9).collect();
        assert_eq!(
            head,
            [
                "SOURCE_FILE@0..116",
                "  FN@0..50",
                "    FN_KW@0..2 \"fn\"",
                "    WHITESPACE@2..3 \" \"",
                "    NAME@3..7",
                "      IDENT@3..7 \"main\"",
                "    PARAM_LIST@7..9",
                "      L_PAREN@7..8 \"(\"",
                "      R_PAREN@8..9 \")\"",
            ]
        );
        assert!(listing.contains("WHITESPACE@11..16 \"\\n    \""), "line breaks are escaped: {listing}");
        assert!(listing.contains("ATTR@") || listing.contains("MODULE@"), "the test module is in it");
    }

    #[test]
    fn a_server_that_answers_with_text_or_a_hostile_tree_gets_no_listing() {
        assert_eq!(syntax_tree_listing("SOURCE_FILE@0..3\n  FN@0..3\n", ""), None);
        assert_eq!(syntax_tree_listing("{\"nope\": 1}", ""), None);
        // Offsets that do not fit the text or a character boundary lose the token text, not the tree.
        let odd = r#"{"type":"Node","kind":"A","start":[0,0,0],"end":[9,0,9],"children":[{"type":"Token","kind":"T","start":[0,0,0],"end":[1,0,1]},{"type":"Token","kind":"U","start":[0,0,0],"end":[99,0,99]}]}"#;
        assert_eq!(syntax_tree_listing(odd, "ğ").unwrap(), "A@0..9\n  T@0..1\n  U@0..99\n");
        let nested =
            |levels: usize| format!("{}{}", r#"{"type":"Node","kind":"N","start":[0,0,0],"end":[0,0,0],"children":["#.repeat(levels), "]}".repeat(levels));
        assert_eq!(syntax_tree_listing(&nested(30), "").unwrap().lines().count(), 30);
        // JSON nested beyond the parser's limit is refused instead of overflowing the stack.
        assert_eq!(syntax_tree_listing(&nested(100_000), ""), None);
    }

    #[test]
    fn the_memory_layout_is_listed_as_a_tree_with_sizes() {
        let answer = serde_json::json!({ "nodes": [
            { "itemName": "Point", "typename": "Point", "size": 8, "alignment": 4, "offset": 0, "parentIdx": -1, "childrenStart": 1, "childrenLen": 2 },
            { "itemName": "x", "typename": "i32", "size": 4, "alignment": 4, "offset": 0, "parentIdx": 0, "childrenStart": -1, "childrenLen": 0 },
            { "itemName": "ğ", "typename": "i32", "size": 4, "alignment": 4, "offset": 4, "parentIdx": 0, "childrenStart": -1, "childrenLen": 0 },
        ] });
        assert_eq!(
            memory_layout_listing(&answer).unwrap(),
            "Point: Point  (8 bytes, alignment 4, offset 0)\n  x: i32  (4 bytes, alignment 4, offset 0)\n  ğ: i32  (4 bytes, alignment 4, offset 4)\n"
        );
    }

    #[test]
    fn a_memory_layout_that_is_empty_or_loops_is_not_followed_forever() {
        assert_eq!(memory_layout_listing(&serde_json::Value::Null), None);
        assert_eq!(memory_layout_listing(&serde_json::json!({ "nodes": [] })), None);
        let looping = serde_json::json!({ "nodes": [{ "itemName": "a", "typename": "A", "childrenStart": 0, "childrenLen": 5 }] });
        assert_eq!(memory_layout_listing(&looping).unwrap(), "a: A  (0 bytes, alignment 0, offset 0)\n");
        let past = serde_json::json!({ "nodes": [{ "itemName": "a", "typename": "A", "childrenStart": 7, "childrenLen": u64::MAX }] });
        assert_eq!(memory_layout_listing(&past).unwrap().lines().count(), 1);
    }

    #[test]
    fn a_title_cannot_start_a_second_block() {
        assert_eq!(markdown_document("a\nb", "body\n\n"), "# a b\n\nbody\n");
    }
}
