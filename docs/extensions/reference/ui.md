# Views reference

<!-- Checked against crates/ext-ui by `cargo test -p ext-ui the_reference_page_matches_the_code`: every element has a
section here and every `json view` and `json event` example is accepted as written. -->

A view is a tree of elements that Codeyard draws itself, with the user's theme, keyboard and screen reader. There
are no webviews and no colour or font control: you pick tones and spacing steps, and themes and high contrast work
without any effort from you. The guide is in [Views](../views.md); this page is the exact format.

The `ui` functions of both SDKs write this format ([Views](../views.md#build-it-with-the-sdk)); this page is what they
produce and what a hand-written tree must look like. The mock hosts and `cyx test` check a tree with the same code as
Codeyard (crates/ext-ui).

## How a view is drawn

1. You declare the view in the manifest (`[[views]]` with `id`, `title` and `location = "sidebar" | "bottom" | "editor"`).
2. When the user opens it, Codeyard starts your extension (reason `view:<id>`) and sends `request.render(<id>)`.
3. You answer with `response.view(json)`: the tree below, as one JSON string.
4. When your data changes, call `ui.invalidate(<id>)`. Codeyard sends `render` again, compares the new tree with the
   old one by `key` and keeps what the user typed, ticked, selected, expanded and scrolled.
5. What the user does arrives as `request.ui-event(<id>, event)`, with the event as JSON (see [Events](#events)).

Changing the colour theme or the interface scale redraws the view without calling your extension.

## The tree

Each node is a JSON object:

| Field | | |
|---|---|---|
| `element` | required | The element: `{"<kind>": {properties}}`, or just `"divider"`. |
| `key` | see below | Names the element among its siblings. Any text without control characters, at most 128 characters. |
| `children` | optional | Only on `column`, `row`, `list`, `tree`, `table`, `empty-state`, `split` and `code-input`. A `split` requires two children. |

Interactive elements (`button`, `text-input`, `code-input`, `checkbox`, `select`, `list`, `tree`, `table`, `link`) and every row of
a list, table or tree need a `key`. Keys are unique among siblings. The keys from the root down to an element (skipping
elements without one) are its *path*; events name elements by their path.

Unknown elements and unknown properties are refused, so a typo is an error you see, not a silent gap. Properties
marked *optional* may be left out.

```json view
{
  "element": {"column": {"gap": 2, "pad": 2}},
  "children": [
    {"element": {"heading": {"text": "Deployments", "level": 2}}},
    {"key": "refresh", "element": {"button": {"label": "Refresh", "icon": "refresh"}}},
    {"key": "deploys", "element": {"list": {"label": "Deployments", "selection": "one"}}, "children": [
      {"key": "d1", "element": {"text": {"text": "web: ready", "tone": "success"}}},
      {"key": "d2", "element": {"text": {"text": "api: building", "tone": "warning"}}}
    ]}
  ]
}
```

### Tones and spacing

- **Tone**: `neutral` (default), `accent`, `success`, `warning`, `danger`, `muted`. The theme picks the colour.
- **Spacing step** (`gap`, `pad`): `0` (none) to `4` (widest). Codeyard maps steps to its spacing scale.
- **Selection** (lists, tables, trees): `none` (default), `one`, `many`.
- **Icons** are product icon names (`refresh`, `git-branch`, `play`). An unknown name draws a neutral placeholder.

## Elements

Some properties and events are marked "Needs API 1.4": `hint` on `button`, `text-input`, `checkbox` and `select`,
`selected` on `button`, `row-actions` on `table`, and the `row-action` and `cancel` events. An older Codeyard refuses a
view that has any of these properties (it reads the view as malformed), so an extension that also supports older
versions sets them only when `ctx.env().api_version` (Rust) or `ctx.env().apiVersion` (TypeScript) is 1.4.0 or newer.
The events are never sent by an older Codeyard, and `cancel` goes only to an extension built for API 1.4 or later.
TypeScript extensions do not receive `cancel` yet: the TypeScript toolchain builds against API 1.1.

A `hint` is one line of help text for its control, shown as its help: 1 to 300 characters, not blank (leave the property
out instead), with no control or invisible characters.

### `column`

Children top to bottom. Properties: `gap` (optional), `pad` (optional).

### `row`

Children left to right. Properties: `gap` (optional), `pad` (optional). A row inside a `table` is one table row: it
needs a key and one child per column.

### `split`

The first child is the navigator and the second is the main content. A divider separates them. The navigator sits
to the left in a wide view and above the content in a narrow view. Tab order follows the same child order in both
layouts.

```json view
{
  "element": {"split": {}},
  "children": [
    {"key": "objects", "element": {"tree": {"label": "Objects", "selection": "one"}}, "children": [
      {"key": "orders", "element": {"tree": {"label": "Orders"}}}
    ]},
    {"element": {"heading": {"text": "Orders", "level": 2}}}
  ]
}
```

### `text`

Properties: `text`, `tone` (optional). At most 4096 characters.

### `heading`

Properties: `text`, `level` (1 to 3).

### `icon`

Properties: `icon`, `tone` (optional), `label` (optional). Without a label the icon is decorative and screen readers
skip it.

### `image`

Properties: `source`, `alt`. `source` is `{"bytes": "<base64>"}` (PNG, JPEG, GIF, WebP or SVG, at most 1 MB) or
`{"url": "https://…"}`. An empty `alt` marks the image as decorative.

URL images are fetched by Codeyard through your `net` permission: the host must be in `net` and the folder trusted.
The response may be at most 1 MB and must be one of the formats above. Images are fetched only while the view is on
screen and kept by URL until it closes, at most 64 URLs per view. Until an image arrives, and when it is refused or
fails, the `alt` text is shown; a refusal is listed in the Inspector.

### `button`

Properties: `label`, `icon` (optional), `tone` (optional; `accent` marks the primary action), `disabled` (optional),
`hint` (optional), `selected` (optional). Sends `click`.

`hint` is a line of help text for the control (see [Elements](#elements)). Needs API 1.4. `selected` draws the button
pressed, for one that shows a state, such as a toggle. Needs API 1.4.

### `text-input`

Properties: `label`, `placeholder` (optional), `value` (optional), `multiline` (optional), `disabled` (optional),
`hint` (optional, a line of help text, not blank; needs API 1.4). `value` is the starting text; after that
Codeyard keeps what the user types across renders. Send a different `value` to replace it. Sends `change` when the
user pauses typing or presses a view button. Enter submits a single-line input. In a multiline input, Enter starts a new line and Cmd+Enter (Ctrl+Enter on other platforms) sends `submit`.

### `code-input`

Properties include `label`, `placeholder` (optional), `value` (optional), and `disabled` (optional).
A monospace input with a seven-line viewport that scrolls in both directions. It keeps the same
keyed text state and sends the same `change` and `submit` events as a multiline `text-input`.
Users can extend a selection with Shift and the arrow keys or by dragging. Editing and clipboard
shortcuts operate on the selected text. The `submit` event carries the entire field value and includes
a `selection` range when part of a code input is selected.
Code inputs support undo and redo shortcuts. Undo and redo emit a normal `change` event.
Replacing a field's value from the extension clears its edit history.
Cmd/Ctrl+] and Cmd/Ctrl+[ adjust indentation on the selected lines or the caret line.
For SQL code inputs with `SELECT` and `FROM` keyword suggestions, Cmd/Ctrl+/ toggles portable SQL line comments.
Cmd/Ctrl+Shift+Enter in those inputs sends `submit-at-cursor`.

Use `ui::code_input(…).suggestions(…)` in Rust or `ui.codeInput(…, { suggestions })` in TypeScript to offer
completions. Each suggestion has a visible label and exact insertion text. Accepting one edits the field and
follows its standard `change` behavior.

### `code-suggestions`

Properties include `items`, a list of `{"label": …, "insert_text": …}`. A `code-input` may contain one
`code-suggestions` child. The child has no key or children of its own. A list supports up to 1,024 items
and 192 KiB of combined UTF-8 text. Labels and insertion text must be nonempty single lines without
control or deceptive characters. Labels support up to 256 bytes and insertion text up to 512 bytes.

```json view
{
  "key": "query",
  "element": {"code-input": {"label": "SQL"}},
  "children": [
    {"element": {"code-suggestions": {"items": [{"label": "Orders", "insert_text": "\"Orders\""}]}}}
  ]
}
```

### `checkbox`

Properties: `label`, `checked` (optional), `disabled` (optional), `hint` (optional, a line of help text, not
blank; needs API 1.4). Sends `change`.

### `select`

Properties: `label`, `options` (a list of `{"key": …, "label": …}`, at most 256), `selected` (optional, an option's
key), `disabled` (optional), `hint` (optional, a line of help text, not blank; needs API 1.4). Sends `change`.

### `list`

Properties: `label`, `selection` (optional). Each child is a row with a key. At most 10,000 rows; only the rows on
screen are drawn. Sends `select` when the selection changes.

### `tree`

Properties: `label`, `description` (optional), `icon` (optional), `more` (optional page token), `selection`
(optional, only on the outermost tree). The outermost `tree` is the tree; its children are its items, which are
`tree` elements too.

Trees load one page at a time. Send the first page of a level and a `more` token; when the user expands an item that
has no children yet and has `more`, or reaches the "Load more" row of a level, Codeyard sends `expand` with that
token, and you call `ui.invalidate` once the next page is in your tree. An item with no children and no `more` is a
leaf.

```json view
{
  "key": "projects",
  "element": {"tree": {"label": "Projects", "selection": "one", "more": "page-2"}},
  "children": [
    {"key": "web", "element": {"tree": {"label": "web", "description": "3 builds", "more": ""}}},
    {"key": "docs", "element": {"tree": {"label": "docs"}}}
  ]
}
```

### `table`

Properties: `label`, `columns` (headers, 1 to 32), `selection` (optional), `row-actions` (optional). Each child is a
`row` with a key and one child per column. At most 10,000 rows; only the rows on screen are drawn.

`row-actions` is a list of `{"key": …, "label": …}`, at most 20 with unique keys: actions on a row, offered in its
menu. Choosing one sends `row-action` for that row, or for every selected row when the row is selected. Needs API 1.4.

The host makes every table behave like a desktop table. The menu opens on a right click, Shift+F10 or the Menu key. A
right click first selects the row unless it is selected already. No menu opens when `row-actions` is empty. Cmd/Ctrl+C
copies the selected rows, in the order shown, as text: a header row, then one line per row with cells separated by
tabs. Each cell is copied as the text it shows: its texts one after another, with icons left out. A cell that holds a
tab, a line break or `"` is put in quotes, and its own quotes are doubled. So what is copied is what the extension
drew, not the value behind it: a value the extension shortened for display is copied shortened, and a placeholder it
shows (`NULL`, `‹empty›`) is copied as that text. An extension whose cells can differ from their values offers a row
action that copies the exact values. In a `many` table, Cmd/Ctrl+A selects every
row and Shift+click selects from the row last clicked to the clicked one. Both send one `select`.

```json view
{
  "key": "builds",
  "element": {"table": {"label": "Builds", "columns": ["Id", "State"]}},
  "children": [
    {"key": "b1", "element": {"row": {}}, "children": [
      {"element": {"text": {"text": "b1"}}},
      {"element": {"badge": {"text": "ok", "tone": "success"}}}
    ]}
  ]
}
```

### `badge`

Properties: `text`, `tone` (optional).

### `progress`

Properties: `label`, `percent` (optional, 0 to 100; left out when the end is unknown).

### `markdown`

Properties: `source` (CommonMark, at most 64 KB). Drawn natively. Remote images are never loaded, and a link opens
only when the user clicks it and confirms the address.

### `code`

Properties: `source` (at most 64 KB), `language` (optional).

### `key-value`

Properties: `pairs`, a list of `{"name": …, "value": …}` (at most 256).

### `banner`

Properties: `text`, `tone` (optional). A `warning` or `danger` banner is announced by screen readers when it appears.

### `link`

Properties: `label`, `url` (optional, `https:` only). With a `url`, Codeyard shows the full address and opens it in
the browser after the user agrees. Without one, you get a `link` event.

### `divider`

No properties: write `"element": "divider"`.

### `empty-state`

Properties: `title`, `text`, `icon` (optional). Its children are its actions: buttons and links only.

## Events

`request.ui-event` carries one event as JSON. `path` is the element's path (see [The tree](#the-tree)).

```json event
{"click": {"path": ["refresh"]}}
```

```json event
{"change": {"path": ["settings", "name"], "value": {"text": "web"}}}
```

`value` is `{"text": …}` for a text input, `{"checked": true}` for a checkbox and `{"choice": "<option key>"}` for a
select.

```json event
{"submit": {"path": ["search"], "text": "deploy"}}
```

```json event
{"submit": {"path": ["sql"], "text": "SELECT 1;\nSELECT 2;", "selection": {"start": 10, "end": 19}}}
```

The optional `selection` range uses UTF-8 byte offsets into `text`, with an inclusive start and an exclusive end.

```json event
{"submit-at-cursor": {"path": ["sql"], "text": "SELECT 1;\nSELECT 2;", "cursor": 14}}
```

The `cursor` points to a UTF-8 byte boundary in the full `text` value. When a selection exists, it points to its moving end.

```json event
{"select": {"path": ["deploys"], "rows": ["d1"]}}
```

`rows` lists every selected row (for a tree: item keys).

```json event
{"expand": {"path": ["projects"], "item": "web", "page": ""}}
```

`item` is the item whose next page is wanted, or `null` for the top level; `page` is that level's `more` token.

```json event
{"link": {"path": ["help"]}}
```

```json event
{"row-action": {"path": ["grid"], "action": "inspect", "rows": ["7"]}}
```

`action` is the key of one of the table's `row-actions`; `rows` are the keys of the rows it applies to. Needs API 1.4.

```json event
{"cancel": {"path": []}}
```

Escape was pressed and nothing in the view took it. `path` is the focused control's path, or `[]` for the view itself
when no control has focus (also after the focused control left the tree: the keyboard stays in the view). Needs API
1.4, and sent only to an extension built for API 1.4 or later; for an older one Escape goes on as before. TypeScript
extensions do not receive it yet, because the TypeScript toolchain builds against API 1.1.

Ignore an event you do not know: a later Codeyard may add events.

## Limits

A view is refused, and the reason shown in place of the view and in your log, when it breaks a rule: at most 8 MB of
JSON, 50,000 elements, 32 levels deep, 10,000 rows per list, table or tree page, labels of 256 characters and body text
of 4096 characters.

## Keyboard and screen readers

You write no accessibility code. Every element is announced with a role and label taken from its kind and text: a
`list` row as a list item labelled with its text, a `table` row as a row of cells, a `tree` item as a tree item, a
`warning` or `danger` banner as an alert. Tab moves between interactive elements. In a list, table or tree the arrow
keys move between rows, Space selects, Right and Left expand and collapse a tree item, and Enter presses a button or
opens a link. On a `select`, Space or Enter opens its options at the current one, Up and Down move, Enter chooses (you
get `change`) and Escape closes them without a change; while it is closed, Up and Down step through the options.

Escape goes first to what has the keyboard: an open menu closes, and a text input or code input closes its completion
list if one is open. Otherwise Escape reaches your view as `cancel`, with the path of the control that has the keyboard,
a text input included, also one that is disabled while your work runs. One Escape is never both.

## What extensions cannot draw over

A view stays inside its place: the sidebar, a panel tab or an editor tab, under a header that names the extension's
publisher. Install consent, workspace trust and sign-in sheets are drawn by Codeyard in a layer views cannot reach, and
an extension cannot open, cover or replace them.
