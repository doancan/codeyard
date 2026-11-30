// `ui` builds what Codeyard draws: every builder and option passes the mock host's check (Codeyard's rules, see
// view-check.test.ts) and writes the reference form of docs/extensions/reference/ui.md.

import assert from "node:assert/strict";
import { test } from "node:test";

import { ui, type ViewNode } from "../src/index.ts";
import { checkView } from "../src/testing/view-check.ts";

const drawn = (tree: ViewNode) => {
  const verdict = checkView(JSON.stringify(tree));
  assert.ok(verdict.ok, verdict.ok ? "" : verdict.message);
  return JSON.parse(JSON.stringify(tree));
};

test("code input only adds a suggestion child when suggestions are supplied", () => {
  const items = [{ label: "Orders", insert_text: '"Orders" ' }];
  assert.deepEqual(drawn(ui.codeInput("query", "SQL", { suggestions: items })), {
    key: "query",
    element: { "code-input": { label: "SQL" } },
    children: [{ element: { "code-suggestions": { items } } }],
  });
  assert.deepEqual(drawn(ui.codeInput("query", "SQL", { suggestions: [] })), drawn(ui.codeInput("query", "SQL")));
});

test("code input suggestion lists have a count and a combined UTF-8 budget", () => {
  const small = { label: "x", insert_text: "x" };
  const maximum = { label: "é".repeat(128), insert_text: "é".repeat(256) };
  for (const [item, count, message] of [
    [small, 1024, "has 1025 suggestions; the limit is 1024"],
    [maximum, 256, "uses 197376 bytes for suggestions; the limit is 196608"],
  ] as const) {
    const check = (length: number) => checkView(JSON.stringify(ui.codeInput("query", "SQL", { suggestions: Array(length).fill(item) })));
    assert.equal(check(count).ok, true);
    const invalid = check(count + 1);
    assert.equal(invalid.ok, false);
    if (!invalid.ok) assert.deepEqual(invalid.problems, [`code-input > code-suggestions#0: ${message}`]);
  }
});

test("every builder writes the form Codeyard reads", () => {
  const tree = ui.column(
    [
      ui.row([ui.text("plain"), ui.text("muted", { tone: "muted" })], { gap: 1 }),
      ui.heading("Title", 2),
      ui.icon("refresh", { tone: "accent", label: "Refresh" }),
      ui.image("https://example.com/a.png", "A"),
      ui.image(new Uint8Array([0x89, 0x50, 0x4e, 0x47]), ""),
      ui.button("go", "Go", { icon: "play", tone: "accent", disabled: true }),
      ui.textInput("name", "Name", { placeholder: "web", value: "api", multiline: true }),
      ui.checkbox("ok", "OK", { checked: true }),
      ui.select("pick", "Pick", [{ key: "a", label: "A" }, { key: "b", label: "B" }], { selected: "b" }),
      ui.list("files", "Files", [ui.text("a.txt", { key: "a" })], { selection: "many" }),
      ui.tree("projects", "Projects", [ui.tree("web", "web", [], { description: "3 builds", icon: "folder", more: "" })], { selection: "one", more: "p2" }),
      ui.table("builds", "Builds", ["Id", "State"], [ui.row([ui.text("b1"), ui.badge("ok", { tone: "success" })], { key: "b1" })]),
      ui.progress("Loading", { percent: 40 }),
      ui.markdown("# Hi"),
      ui.code("fn main() {}", { language: "rust" }),
      ui.keyValue({ Region: "eu" }),
      ui.banner("Careful", { tone: "warning" }),
      ui.link("docs", "Docs", { url: "https://example.com/docs" }),
      ui.divider(),
      ui.emptyState("Nothing", "Yet", [ui.button("add", "Add")], { icon: "inbox" }),
      ui.codeInput("query", "SQL", { placeholder: "SELECT …", value: "SELECT\n  1" }),
    ],
    { gap: 2, pad: 1 },
  );
  const json = drawn(tree);
  assert.deepEqual(json.element, { column: { gap: 2, pad: 1 } });
  assert.deepEqual(json.children[3], { element: { image: { source: { url: "https://example.com/a.png" }, alt: "A" } } });
  assert.deepEqual(json.children[4].element.image.source, { bytes: "iVBORw==" });
  assert.deepEqual(json.children[5], { key: "go", element: { button: { label: "Go", icon: "play", tone: "accent", disabled: true } } });
  assert.deepEqual(json.children[11].children[0], {
    key: "b1",
    element: { row: {} },
    children: [{ element: { text: { text: "b1" } } }, { element: { badge: { text: "ok", tone: "success" } } }],
  });
  assert.deepEqual(json.children[15], { element: { "key-value": { pairs: [{ name: "Region", value: "eu" }] } } });
  assert.deepEqual(json.children[18], { element: "divider" });
  assert.deepEqual(json.children[20], { key: "query", element: { "code-input": { label: "SQL", placeholder: "SELECT …", value: "SELECT\n  1" } } });
});

test("the template's tree is the reference form", () => {
  assert.deepEqual(drawn(ui.column([ui.heading("Clicks", 2), ui.text("2"), ui.button("add", "Add one")])), {
    element: { column: {} },
    children: [
      { element: { heading: { text: "Clicks", level: 2 } } },
      { element: { text: { text: "2" } } },
      { key: "add", element: { button: { label: "Add one" } } },
    ],
  });
});

test("image bytes are padded base64", () => {
  for (let len = 0; len < 8; len++) {
    const bytes = Uint8Array.from({ length: len }, (_, i) => i * 37 + 1);
    const node = ui.image(bytes, "") as { element: { image: { source: { bytes: string } } } };
    assert.deepEqual(new Uint8Array(Buffer.from(node.element.image.source.bytes, "base64")), bytes);
    assert.equal(node.element.image.source.bytes, Buffer.from(bytes).toString("base64"));
  }
});

test("split places the navigator before the content", () => {
  assert.deepEqual(drawn(ui.split(ui.text("Navigator"), ui.text("Content"), { key: "layout" })), {
    key: "layout",
    element: { split: {} },
    children: [{ element: { text: { text: "Navigator" } } }, { element: { text: { text: "Content" } } }],
  });
});
