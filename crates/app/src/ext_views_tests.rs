//! Extension views (#103): where they appear, what the host keeps across renders, the 22 elements by keyboard and
//! screen reader, 10k-row lists, theme changes without an extension call, the consent sheet out of reach, and a real
//! exthost drawing a view and hearing its clicks.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ext_ui::{Choice, Element, HttpsUrl, IconName, ImageSource, Node, PageToken, Pair, Selection, Space, Tone};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::ui::ActiveTheme;
use crate::workbench::Workbench;

const PROBE: &[u8] = include_bytes!("../../ext-host/testdata/probe.wasm");
/// A component built for this API (it imports nothing and is never run): a view of it gets the events of API 1.4.
const API_1_4: &[u8] = include_bytes!("../../ext-pkg/testdata/guest.wasm");

const MANIFEST: &str = r#"[extension]
id = "you.probe"
version = "1.0.0"
name = "Probe"
license = "MIT"

[code]
entry = "Cargo.toml"

[permissions]
read = ["a.txt"]
net = ["api.example.com"]
# The probe also imports `auth` and `secrets` (#105).
auth = ["github"]
secrets = true
why = "Tests every part of the host."

[[views]]
id = "counter"
title = "Counter"
location = "sidebar"

[[views]]
id = "log"
title = "Build Log"
location = "bottom"

[[views]]
id = "board"
title = "Board"
location = "editor"
"#;

pub(crate) const SIDE: &str = "you.probe.counter";
const BOTTOM: &str = "you.probe.log";
pub(crate) const EDITOR: &str = "you.probe.board";

#[path = "ext_views_when_images_tests.rs"]
mod when_images;

fn config_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("codeyard-extviews-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The folder `config_dir(name)` made, as it is.
fn config_dir_kept(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("codeyard-extviews-{name}-{}", std::process::id()))
}

fn install(cfg: &Path, manifest: &str, wasm: &[u8]) {
    let entries = vec![
        ext_pkg::Entry { path: ext_manifest::FILE_NAME.into(), data: manifest.as_bytes().to_vec(), executable: false },
        ext_pkg::Entry { path: "Cargo.toml".into(), data: Vec::new(), executable: false },
        ext_pkg::Entry { path: ext_pkg::COMPONENT.into(), data: wasm.to_vec(), executable: false },
    ];
    let (bytes, _) = ext_pkg::write(entries).expect("the probe passes the import check");
    crate::ext::store(cfg).install(&bytes, ext_core::Source::File { path: "/downloads/probe.cyx".into() }).expect("installs");
}

/// A window with the probe installed. `offline`: requests and events are recorded instead of sent.
pub(crate) fn setup<'a>(cx: &'a mut TestAppContext, name: &str, offline: bool) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    setup_with(cx, name, offline, MANIFEST, None)
}

/// `setup`, offline, with the probe's manifest on a component built for API 1.4 (the probe itself was built for 1.1):
/// its views get `cancel`.
pub(crate) fn setup_api_1_4<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    setup_component(cx, name, true, MANIFEST, None, API_1_4)
}

/// `setup` with another manifest for the probe, and a `settings.jsonc`.
fn setup_with<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    offline: bool,
    manifest: &str,
    settings: Option<&str>,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    setup_component(cx, name, offline, manifest, settings, PROBE)
}

fn setup_component<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    offline: bool,
    manifest: &str,
    settings: Option<&str>,
    wasm: &[u8],
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let cfg = config_dir(name);
    install(&cfg, manifest, wasm);
    if let Some(s) = settings {
        std::fs::write(cfg.join("settings.jsonc"), s).unwrap();
    }
    cx.update(|cx| {
        crate::bind_keys(cx);
        cx.set_global(ActiveTheme(theme::DARK));
        cx.set_global(crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    });
    let (wb, cx) = cx.add_window_view(move |window, cx| Workbench::with_state(state::State::in_memory().ok(), Some(cfg), window, cx));
    cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
    wb.update_in(cx, |wb, window, cx| {
        // Offline, the probe never runs: it is loaded even where the exthost or its sandbox is missing.
        let _guard = offline.then(crate::ext_runtime::load_without_exthost_for_test);
        wb.reload_config_for_test(window, cx);
        if offline {
            wb.ext_views_offline_for_test();
        }
    });
    cx.run_until_parked();
    (wb, cx)
}

pub(crate) fn open(wb: &Entity<Workbench>, cx: &mut VisualTestContext, id: &str) {
    let id = id.to_string();
    wb.update_in(cx, |wb, window, cx| wb.open_ext_view_for_test(&id, window, cx));
    cx.run_until_parked();
}

pub(crate) fn render(wb: &Entity<Workbench>, cx: &mut VisualTestContext, id: &str, tree: &Node) {
    let (id, json) = (id.to_string(), ext_ui::encode_json(tree));
    wb.update_in(cx, |wb, window, cx| wb.ext_view_render_for_test(&id, &json, window, cx));
    cx.run_until_parked();
}

/// A key pressed and released (buttons, checkboxes and links act on the release, as everywhere in the app).
fn press(cx: &mut VisualTestContext, key: &str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    cx.update(|window, cx| {
        window.dispatch_event(gpui::PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: false }), cx);
        window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
    });
    cx.run_until_parked();
}

pub(crate) fn text(t: &str) -> Node {
    Node::new(Element::Text { text: t.into(), tone: Tone::Neutral })
}

pub(crate) fn column(children: impl IntoIterator<Item = Node>) -> Node {
    Node::new(Element::Column { gap: Space(2), pad: Space(0) }).children(children)
}

pub(crate) fn button(key: &str, label: &str) -> Node {
    Node::new(Element::Button { label: label.into(), icon: None, tone: Tone::Neutral, disabled: false, hint: None, selected: false }).key(key)
}

fn input(key: &str, value: &str) -> Node {
    Node::new(Element::TextInput { label: "Name".into(), placeholder: "your name".into(), value: value.into(), multiline: false, disabled: false, hint: None })
        .key(key)
}

fn item(key: &str, more: Option<&str>) -> Node {
    Node::new(Element::Tree { label: key.into(), description: None, icon: None, more: more.map(|m| PageToken(m.into())), selection: Selection::None }).key(key)
}

/// One of each of the 22 elements.
fn every_element() -> Node {
    // 1×1 PNG.
    let png = vec![
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84,
        120, 218, 99, 100, 96, 248, 95, 15, 0, 2, 135, 1, 128, 235, 71, 186, 146, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    column([
        Node::new(Element::Heading { text: "Deployments".into(), level: 1 }),
        Node::new(Element::Banner { text: "Token expires soon".into(), tone: Tone::Warning }),
        Node::new(Element::Row { gap: Space(2), pad: Space(1) }).children([
            Node::new(Element::Icon { icon: IconName("rocket".into()), tone: Tone::Accent, label: Some("Live".into()) }),
            text("Production"),
            Node::new(Element::Badge { text: "ready".into(), tone: Tone::Success }),
        ]),
        Node::new(Element::Image { source: ImageSource::Bytes(png), alt: "Logo".into() }),
        Node::new(Element::Button {
            label: "Deploy".into(),
            icon: Some(IconName("play".into())),
            tone: Tone::Accent,
            disabled: false,
            hint: None,
            selected: false,
        })
        .key("deploy"),
        input("name", "web"),
        Node::new(Element::Checkbox { label: "Preview only".into(), checked: true, disabled: false, hint: None }).key("preview"),
        Node::new(Element::Select {
            label: "Region".into(),
            options: vec![Choice { key: "fra".into(), label: "Frankfurt".into() }, Choice { key: "iad".into(), label: "Virginia".into() }],
            selected: Some("fra".into()),
            disabled: false,
            hint: None,
        })
        .key("region"),
        Node::new(Element::List { label: "Recent".into(), selection: Selection::One }).key("recent").children([text("one").key("1"), text("two").key("2")]),
        Node::new(Element::Tree { label: "Projects".into(), description: None, icon: None, more: Some(PageToken("p2".into())), selection: Selection::One })
            .key("projects")
            .children([item("web", None).child(item("api", None)), item("docs", Some(""))]),
        Node::new(Element::Table { label: "Builds".into(), columns: vec!["Id".into(), "State".into()], selection: Selection::None, row_actions: Vec::new() })
            .key("builds")
            .child(Node::new(Element::Row { gap: Space(0), pad: Space(0) }).key("b1").children([text("b1"), text("ok")])),
        Node::new(Element::Progress { label: "Uploading".into(), percent: Some(40) }),
        Node::new(Element::Markdown { source: "# Notes\n\nSee [the docs](https://example.com) ![remote](https://example.com/a.png)\n".into() }),
        Node::new(Element::Code { source: "fn main() {}\n".into(), language: Some("rust".into()) }),
        Node::new(Element::KeyValue { pairs: vec![Pair { name: "Region".into(), value: "fra1".into() }] }),
        Node::new(Element::Link { label: "Dashboard".into(), url: Some(HttpsUrl::parse("https://example.com/dash").unwrap()) }).key("dash"),
        Node::new(Element::Divider),
        Node::new(Element::EmptyState { title: "No deployments".into(), text: "Push to deploy.".into(), icon: Some(IconName("cloud".into())) })
            .child(button("connect", "Connect")),
    ])
}

#[gpui::test]
fn views_appear_in_their_places_and_name_the_publisher(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "places", true);
    let labels = wb.read_with(cx, |wb, _| wb.command_labels_for_test());
    for title in ["Counter", "Build Log", "Board"] {
        assert!(labels.iter().any(|l| l == &format!("Open View: {title} (you)")), "{labels:?}");
    }
    assert!(cx.debug_bounds("act-ext-view-0").is_some(), "the sidebar view has an activity bar button");
    open(&wb, cx, SIDE);
    open(&wb, cx, BOTTOM);
    open(&wb, cx, EDITOR);
    let shown = wb.read_with(cx, |wb, _| wb.ext_view_shown_for_test());
    assert_eq!(shown, (Some(SIDE.into()), Some(BOTTOM.into()), Some(EDITOR.into())));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_renders_for_test()), 3, "opening each view asks for its tree once");
    assert!(cx.debug_bounds("ext-view-tab-0").is_some(), "the bottom view has a panel tab");
    // Each view's frame names the publisher.
    for id in [SIDE, BOTTOM, EDITOR] {
        render(&wb, cx, id, &column([text(id)]));
    }
    for sel in ["ext-view-publisher-0", "ext-view-publisher-1", "ext-view-publisher-2"] {
        assert!(cx.debug_bounds(sel).is_some(), "{sel}: every view shows its publisher");
    }
}

#[gpui::test]
fn renders_are_diffed_by_key_and_input_survives_them(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "diff", true);
    open(&wb, cx, SIDE);
    render(&wb, cx, SIDE, &column([text("a"), input("name", "web"), button("go", "Go")]));
    // The user types; the extension draws again with the same starting value: the typed text stays.
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(SIDE, window, cx));
    cx.simulate_keystrokes("end - a p p");
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(SIDE, &["name"])).as_deref(), Some("web-app"));
    render(&wb, cx, SIDE, &column([text("b"), input("name", "web"), button("go", "Go")]));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(SIDE, &["name"])).as_deref(), Some("web-app"));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_last_ops_for_test(SIDE)), 1, "one text changed: one operation");
    // A pause in typing sends one `change`; Enter sends `submit`.
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    assert!(events.contains(&r#"{"change":{"path":["name"],"value":{"text":"web-app"}}}"#.to_string()), "{events:?}");
    assert!(events.contains(&r#"{"submit":{"path":["name"],"text":"web-app"}}"#.to_string()), "{events:?}");
    // A refused tree is shown as an error in place of the view, with the reason.
    let id = SIDE.to_string();
    wb.update_in(cx, |wb, window, cx| wb.ext_view_render_for_test(&id, r#"{"element": {"buton": {}}}"#, window, cx));
    assert!(wb.read_with(cx, |wb, _| wb.ext_view_error_for_test(SIDE)).is_some_and(|e| e.contains("buton")));
    // `invalidate` asks again; at most one request is on its way.
    let before = wb.read_with(cx, |wb, _| wb.ext_view_renders_for_test());
    wb.update_in(cx, |wb, window, cx| {
        wb.ext_view_invalidate_for_test("you.probe", "counter", window, cx);
        wb.ext_view_invalidate_for_test("you.probe", "counter", window, cx);
        wb.ext_view_invalidate_for_test("you.probe", "log", window, cx);
    });
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_renders_for_test()), before + 1, "a view not opened is not drawn; two invalidations are one render");
}

#[gpui::test]
fn clicking_a_view_button_sends_the_latest_input_first(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "input-flush", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([input("sql", ""), button("run", "Run")]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("s q l");
    cx.simulate_keystrokes("tab");
    press(cx, "space");
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();

    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    assert_eq!(events, [r#"{"change":{"path":["sql"],"value":{"text":"sql"}}}"#, r#"{"click":{"path":["run"]}}"#,],);
}

#[gpui::test]
fn split_reflows_at_narrow_width_and_preserves_keyboard_order(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "native-split", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &Node::new(Element::Split {}).children([button("navigate", "Navigate"), button("run-query", "Run query")]));
    let navigator_bounds = |cx: &mut VisualTestContext| {
        ["ext-view-0:r:split:navigator", "ext-view-1:r:split:navigator", "ext-view-2:r:split:navigator"]
            .into_iter()
            .find_map(|id| cx.debug_bounds(id))
            .expect("a navigator was drawn for the editor view")
    };
    let content_bounds = |cx: &mut VisualTestContext| {
        ["ext-view-0:r:split:content", "ext-view-1:r:split:content", "ext-view-2:r:split:content"]
            .into_iter()
            .find_map(|id| cx.debug_bounds(id))
            .expect("a content pane was drawn for the editor view")
    };
    let navigator = navigator_bounds(cx);
    let content = content_bounds(cx);
    assert!(navigator.right() < content.left(), "wide panes should be beside each other");
    assert_eq!(navigator.size.width, gpui::px(220.));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("navigate"));
    cx.simulate_keystrokes("tab");
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("run-query"));

    cx.simulate_resize(gpui::size(gpui::px(540.), gpui::px(800.)));
    cx.run_until_parked();
    let navigator = navigator_bounds(cx);
    let content = content_bounds(cx);
    assert!(navigator.bottom() < content.top(), "narrow panes should be stacked");
    assert_eq!(navigator.size.width, content.size.width);
    assert!(navigator.size.height <= gpui::px(208.));
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("run-query"));
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("navigate"));
}

#[gpui::test]
fn packaged_database_landing_reflows_and_keeps_saved_connections_reachable(cx: &mut TestAppContext) {
    const VIEW: &str = "codeyard.database.database";
    const PACKAGE_ENV: &str = "CODEYARD_TEST_DB_LANDING_PACKAGE";
    let Some(package) = std::env::var_os(PACKAGE_ENV).map(PathBuf::from) else {
        eprintln!("skipped: set {PACKAGE_ENV} to a locally built Database Manager .cyx");
        return;
    };
    assert!(crate::ext_runtime::code_runs_here(&VIEW).is_ok(), "the packaged landing smoke requires a local extension host");
    let cfg = config_dir("database-landing-package");
    std::fs::write(cfg.join("settings.jsonc"), r#"{"security.workspaceTrust.enabled":false}"#).unwrap();
    crate::ext::store(&cfg)
        .install(&std::fs::read(&package).unwrap(), ext_core::Source::File { path: package.to_string_lossy().into_owned() })
        .expect("installs the Database Manager package");
    let data = crate::ext::data_root(&cfg).join("data/codeyard.database/storage");
    std::fs::create_dir_all(&data).unwrap();
    let long_name = format!("01 {}", "W".repeat(73));
    let profiles: Vec<_> = (1..=8)
        .map(|id| {
            let name = if id == 1 { long_name.clone() } else { format!("{id:02} fixture") };
            serde_json::json!({"id":id,"name":name,"engine":"postgres","host":"db.example.test","port":5432,"database":"inventory","user":"reader","local_plaintext":false,"environment":"development"})
        })
        .collect();
    std::fs::write(data.join("73617665642d70726f66696c6573"), serde_json::to_vec(&profiles).unwrap()).unwrap();

    cx.update(|cx| {
        crate::bind_keys(cx);
        cx.set_global(ActiveTheme(theme::DARK));
        cx.set_global(crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    });
    let (wb, cx) = cx.add_window_view(|window, cx| Workbench::with_state(state::State::in_memory().ok(), Some(cfg.clone()), window, cx));
    cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
    wb.update_in(cx, |wb, window, cx| wb.reload_config_for_test(window, cx));
    open(&wb, cx, VIEW);
    let deadline = Instant::now() + Duration::from_secs(45 * crate::test_sshd::timeout_scale());
    let order = loop {
        cx.run_until_parked();
        let order = wb.read_with(cx, |wb, _| wb.ext_view_focus_order_for_test(VIEW));
        if !order.is_empty() {
            break order;
        }
        assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_error_for_test(VIEW)), None);
        assert!(Instant::now() < deadline, "the packaged Database Manager view did not render");
        std::thread::sleep(Duration::from_millis(20));
    };
    for selector in ["ext-view-publisher-0", "ext-view-publisher-1", "ext-view-publisher-2"] {
        assert!(cx.debug_bounds(selector).is_none(), "the database editor does not repeat its identity above the body");
    }
    assert_eq!(
        order,
        [
            "new-connection",
            "saved-profiles",
            "manage-connections",
            "open-saved-profile-1",
            "open-saved-profile-2",
            "open-saved-profile-3",
            "open-saved-profile-4",
            "open-saved-profile-5",
            "open-saved-profile-6"
        ]
    );
    let access = wb.update_in(cx, |wb, window, _| wb.ext_view_access_for_test(window));
    assert!(access.iter().any(|(role, label, action)| role == "Button" && label == &long_name && *action));
    assert!(access.iter().any(|(_, label, _)| label == "PostgreSQL · db.example.test:5432/inventory"));
    assert!(access.iter().any(|(_, label, _)| label == "Development · Read-only"));

    macro_rules! button_bounds {
        ($key:literal) => {
            [concat!("ext-view-0:button:", $key), concat!("ext-view-1:button:", $key), concat!("ext-view-2:button:", $key)]
                .into_iter()
                .find_map(|selector| cx.debug_bounds(selector))
                .expect(concat!("missing bounds for ", $key))
        };
    }
    let action = button_bounds!("new-connection");
    let manage = button_bounds!("manage-connections");
    assert_eq!(action.top(), manage.top(), "wide action buttons should share a row");
    cx.simulate_resize(gpui::size(gpui::px(420.), gpui::px(700.)));
    cx.run_until_parked();
    assert!(button_bounds!("manage-connections").top() > button_bounds!("new-connection").top(), "narrow actions should wrap");
    let frame = ["ext-view-0", "ext-view-1", "ext-view-2"].into_iter().find_map(|selector| cx.debug_bounds(selector)).expect("extension frame");
    let long_profile = button_bounds!("open-saved-profile-1");
    assert!(long_profile.left() >= frame.left() && long_profile.right() <= frame.right(), "wide profile label should stay within the viewport");
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(VIEW, window, cx));
    for key in &order {
        assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(VIEW, window)).as_ref(), Some(key));
        cx.simulate_keystrokes("tab");
    }
    drop(wb);
    std::fs::remove_dir_all(cfg).unwrap();
}

#[gpui::test]
fn code_input_keeps_results_visible_and_reveals_the_caret(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollWheelEvent, point, px};

    let (wb, cx) = setup(cx, "code-input", true);
    open(&wb, cx, EDITOR);
    let original = format!("{}\n{}", (0..12).map(|i| format!("SELECT {i}")).collect::<Vec<_>>().join("\n"), "x".repeat(220));
    let view = column([
        Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: "SELECT …".into(), value: original.clone(), disabled: false }).key("query"),
        Node::new(Element::Table { label: "Results".into(), columns: vec!["Value".into()], selection: Selection::None, row_actions: Vec::new() })
            .key("results")
            .child(Node::new(Element::Row { gap: Space(0), pad: Space(0) }).key("r1").child(text("1"))),
    ]);
    render(&wb, cx, EDITOR, &view);
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_error_for_test(EDITOR)), None);
    const VIEWPORT: &str = "extension-code-viewport";
    const FIRST_LINE: &str = "extension-code-line-0";
    const RESULT: &str = "ext-view-0:r.1:header:0";
    let editor = cx.debug_bounds(VIEWPORT).expect("code viewport");
    let first = cx.debug_bounds(FIRST_LINE).expect("first SQL line");
    let result = cx.debug_bounds(RESULT).expect("result header remains visible");
    assert!(editor.size.width > px(500.));
    assert_eq!(editor.size.height, px(134.));
    assert!(editor.bottom() < result.top());

    cx.simulate_event(ScrollWheelEvent { position: editor.center(), delta: ScrollDelta::Pixels(point(px(0.), -px(36.))), ..Default::default() });
    cx.run_until_parked();
    assert!(cx.debug_bounds(FIRST_LINE).unwrap().top() < first.top());
    assert_eq!(cx.debug_bounds(RESULT), Some(result));

    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    assert!(cx.debug_bounds(FIRST_LINE).unwrap().left() < first.left(), "the caret is revealed on a long line");
    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds(FIRST_LINE), Some(first));
    assert_eq!(cx.debug_bounds(RESULT), Some(result));

    cx.simulate_keystrokes("shift-down shift-down shift-down shift-down shift-down shift-down shift-down shift-down");
    cx.run_until_parked();
    assert!(cx.debug_bounds(FIRST_LINE).unwrap().top() < first.top(), "extending the selection reveals the endpoint below the viewport");
    assert_eq!(cx.debug_bounds(RESULT), Some(result));
    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds(FIRST_LINE), Some(first));

    cx.simulate_keystrokes("down x end enter");
    assert!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).iter().all(|event| !event.contains("submit")));
    let edited = format!("{}\n", original.replacen("SELECT 1", "xSELECT 1", 1));
    render(&wb, cx, EDITOR, &view);
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["query"])), Some(edited.clone()));
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" });
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    let event = serde_json::json!({"submit": {"path": ["query"], "text": edited}});
    assert_eq!(events.last().map(|text| serde_json::from_str::<serde_json::Value>(text).unwrap()), Some(event));
}

#[gpui::test]
fn hiding_sql_editor_preserves_result_scroll_and_keyboard_navigation(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, ScrollDelta, ScrollWheelEvent, point, px};

    let (wb, cx) = setup(cx, "sql-editor-visibility", true);
    open(&wb, cx, EDITOR);
    let columns: Vec<_> = (0..14).map(|i| format!("Field {i}")).collect();
    let results = Node::new(Element::Table { label: "Query results".into(), columns: columns.clone(), selection: Selection::Many, row_actions: Vec::new() })
        .key("grid-8")
        .children((0..40).map(|index| {
            Node::new(Element::Row { gap: Space(0), pad: Space(0) }).key(index.to_string().as_str()).children(columns.iter().map(|label| text(label)))
        }));
    let view = |sql: Option<(&str, &str)>| {
        let editor = column(sql.map(|(key, value)| {
            Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: "SELECT …".into(), value: value.into(), disabled: false }).key(key)
        }));
        let controls = column([button("toggle-query-editor", if sql.is_some() { "Focus results" } else { "Show SQL editor" })]);
        column([editor, controls, results.clone()]).key("connection-1")
    };
    const OLD_FIELD: &str = "sql-input-1-1";
    const NEW_FIELD: &str = "sql-input-1-1-1";
    const TOGGLE: &str = "ext-view-0:button:connection-1/toggle-query-editor";
    const HEADER: &str = "ext-view-0:r.2:header:0";
    const FIRST_CELL: &str = "ext-view-0:r.2:cell:0:0";
    let focused = |cx: &mut VisualTestContext| wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window));

    render(&wb, cx, EDITOR, &view(Some((OLD_FIELD, "SELECT 1"))));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("end space x");
    let visible = cx.debug_bounds(HEADER).expect("result header below the SQL editor");
    let row = cx.debug_bounds(FIRST_CELL).expect("first virtual result row");
    cx.simulate_event(ScrollWheelEvent {
        position: point(row.left() + px(16.), row.top() + px(8.)),
        delta: ScrollDelta::Pixels(point(-px(180.), px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let shifted = cx.debug_bounds(HEADER).unwrap();
    assert!(shifted.left() < visible.left());

    let toggle = cx.debug_bounds(TOGGLE).expect("collapse button").center();
    cx.simulate_mouse_down(toggle, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(toggle, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    assert_eq!(
        events,
        [
            r#"{"change":{"path":["connection-1","sql-input-1-1"],"value":{"text":"SELECT 1 x"}}}"#,
            r#"{"click":{"path":["connection-1","toggle-query-editor"]}}"#,
        ],
    );
    render(&wb, cx, EDITOR, &view(None));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["connection-1", OLD_FIELD])), None);
    let collapsed = cx.debug_bounds(HEADER).unwrap();
    assert!(collapsed.top() < shifted.top(), "hiding the editor gives the result table more vertical space");
    assert_eq!(collapsed.left(), shifted.left(), "the horizontal viewport keeps its offset");
    assert_eq!(focused(cx).as_deref(), Some("connection-1/toggle-query-editor"));

    press(cx, "tab");
    assert_eq!(focused(cx).as_deref(), Some("connection-1/grid-8"));
    press(cx, "shift-tab");
    assert_eq!(focused(cx).as_deref(), Some("connection-1/toggle-query-editor"));
    press(cx, "space");
    render(&wb, cx, EDITOR, &view(Some((NEW_FIELD, "SELECT 1 x"))));
    assert_eq!(cx.debug_bounds(HEADER), Some(shifted));
    assert_eq!(focused(cx).as_deref(), Some("connection-1/toggle-query-editor"));
    press(cx, "shift-tab");
    assert_eq!(focused(cx).as_deref(), Some("connection-1/sql-input-1-1-1"));
    wb.read_with(cx, |wb, _| {
        assert_eq!(wb.ext_view_text_for_test(EDITOR, &["connection-1", OLD_FIELD]), None);
        assert_eq!(wb.ext_view_text_for_test(EDITOR, &["connection-1", NEW_FIELD]).as_deref(), Some("SELECT 1 x"));
    });
}

#[gpui::test]
fn code_input_keyboard_edits_only_the_selected_sql_range(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "code-input-keyboard-selection", true);
    open(&wb, cx, EDITOR);
    let first_line = "SELECT ord";
    let original = "SELECT ord\n😀x";
    let input = Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: original.into(), disabled: false })
        .key("sql")
        .child(Node::new(Element::CodeSuggestions { items: vec![ext_ui::CodeSuggestion { label: "orders".into(), insert_text: "orders".into() }] }));
    render(&wb, cx, EDITOR, &column([input]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    let read = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).unwrap();
    let clipboard = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text());
    let modifier = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    let to_first_end = format!("home {}", "right ".repeat(first_line.len()));
    cx.simulate_keystrokes(to_first_end.trim());
    cx.simulate_keystrokes("ctrl-space");
    cx.run_until_parked();
    assert!(cx.debug_bounds("code-completion-item-0").is_some());
    cx.simulate_keystrokes("shift-left ctrl-space enter");
    assert_eq!(read(cx), "SELECT or\n\n😀x", "Enter replaces the selection with a newline while completion is suppressed");
    cx.simulate_keystrokes(&format!("{modifier}-a"));
    cx.simulate_input(original);
    cx.simulate_keystrokes(to_first_end.trim());
    cx.simulate_keystrokes("shift-right shift-right");
    cx.simulate_keystrokes(&format!("{modifier}-c"));
    assert_eq!(clipboard(cx).as_deref(), Some("\n😀"));
    assert_eq!(read(cx), original);

    cx.simulate_keystrokes(&format!("{modifier}-enter"));
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    let submitted = serde_json::json!({"submit":{"path":["sql"],"text":original,
        "selection":{"start":first_line.len(),"end":first_line.len() + "\n😀".len()}}});
    assert_eq!(events.last().map(|event| serde_json::from_str::<serde_json::Value>(event).unwrap()), Some(submitted));

    cx.simulate_keystrokes(&format!("{modifier}-a {modifier}-enter"));
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    let submitted = serde_json::json!({"submit":{"path":["sql"],"text":original}});
    assert_eq!(events.last().map(|event| serde_json::from_str::<serde_json::Value>(event).unwrap()), Some(submitted));

    cx.simulate_keystrokes(to_first_end.trim());
    cx.simulate_keystrokes(&format!("shift-right shift-right {modifier}-x"));
    assert_eq!(clipboard(cx).as_deref(), Some("\n😀"));
    assert_eq!(read(cx), "SELECT ordx");
    cx.simulate_keystrokes(&format!("shift-right {modifier}-v"));
    assert_eq!(read(cx), "SELECT ord\n😀");
    cx.simulate_keystrokes("shift-left");
    cx.simulate_input("ğ");
    assert_eq!(read(cx), "SELECT ord\nğ");

    cx.simulate_keystrokes("shift-left left shift-left backspace");
    assert_eq!(read(cx), "SELECT ordğ", "plain Left collapses to the selection start before deleting the preceding newline");
    cx.simulate_keystrokes("home shift-right shift-right right");
    cx.simulate_input("z");
    assert_eq!(read(cx), "SEzLECT ordğ", "plain Right collapses to the selection end without replacing it");
}

#[gpui::test]
fn code_input_undo_and_redo_restore_edit_groups_and_selection(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "code-input-undo-redo", true);
    open(&wb, cx, EDITOR);
    let view = |value: &str| {
        column([
            Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: value.into(), disabled: false })
                .key("sql")
                .child(Node::new(Element::CodeSuggestions { items: vec![ext_ui::CodeSuggestion { label: "orders".into(), insert_text: "orders".into() }] })),
            input("plain", "name"),
        ])
    };
    let original = "SELECT '😀', ";
    render(&wb, cx, EDITOR, &view(original));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    let read = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).unwrap();
    let clipboard = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text());
    let modifier = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    let undo = format!("{modifier}-z");
    let redo = format!("{modifier}-shift-z");

    cx.simulate_keystrokes("end o r d");
    assert_eq!(read(cx), "SELECT '😀', ord");
    cx.simulate_keystrokes(&undo);
    assert_eq!(read(cx), original, "consecutive typing forms one undo step");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { &redo } else { "ctrl-y" });
    assert_eq!(read(cx), "SELECT '😀', ord");
    cx.simulate_keystrokes("ctrl-space tab");
    assert_eq!(read(cx), "SELECT '😀', orders");
    cx.simulate_keystrokes(&undo);
    assert_eq!(read(cx), "SELECT '😀', ord", "completion has its own undo step");
    cx.simulate_keystrokes(&redo);
    assert_eq!(read(cx), "SELECT '😀', orders");

    cx.simulate_keystrokes(&format!("home {}shift-left", "right ".repeat("SELECT '😀".chars().count())));
    cx.simulate_input("é");
    assert_eq!(read(cx), "SELECT 'é', orders");
    cx.simulate_keystrokes(&undo);
    cx.simulate_keystrokes(&format!("{modifier}-c"));
    assert_eq!(read(cx), "SELECT '😀', orders");
    assert_eq!(clipboard(cx).as_deref(), Some("😀"), "undo restores the Unicode selection");
    cx.simulate_keystrokes(&redo);
    assert_eq!(read(cx), "SELECT 'é', orders");

    cx.write_to_clipboard(gpui::ClipboardItem::new_string("客户".into()));
    cx.simulate_keystrokes(&format!("shift-left {modifier}-v"));
    assert_eq!(read(cx), "SELECT '客户', orders");
    cx.simulate_keystrokes(&undo);
    assert_eq!(read(cx), "SELECT 'é', orders");
    cx.simulate_keystrokes(&redo);
    assert_eq!(read(cx), "SELECT '客户', orders");
    cx.simulate_keystrokes(&format!("shift-left shift-left {modifier}-x"));
    assert_eq!(clipboard(cx).as_deref(), Some("客户"));
    assert_eq!(read(cx), "SELECT '', orders");
    cx.simulate_keystrokes(&undo);
    assert_eq!(read(cx), "SELECT '客户', orders");
    cx.simulate_input("x");
    cx.simulate_keystrokes(&redo);
    let edited = "SELECT 'x', orders";
    assert_eq!(read(cx), edited, "new typing after undo clears redo");

    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    let changed = serde_json::json!({"change":{"path":["sql"],"value":{"text":edited}}}).to_string();
    assert!(events.contains(&changed));
    assert!(events.iter().all(|event| !event.contains("\"submit\"")));
    cx.simulate_keystrokes(&format!("{modifier}-enter"));
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    let submitted = serde_json::json!({"submit":{"path":["sql"],"text":edited}}).to_string();
    assert_eq!(events.last(), Some(&submitted));

    let external = "SELECT 'updated externally'";
    render(&wb, cx, EDITOR, &view(external));
    cx.simulate_keystrokes(&undo);
    assert_eq!(read(cx), external, "changing the model value resets undo history");
    cx.simulate_keystrokes("tab end x");
    cx.simulate_keystrokes(&undo);
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["plain"])).as_deref(), Some("namex"));
}

#[gpui::test]
fn sql_code_input_submits_the_active_caret_as_a_utf8_byte_offset(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "sql-cursor-submit", true);
    open(&wb, cx, EDITOR);
    let before_caret = "SELECT '😀";
    let after_caret = "'\nFROM orders";
    let draft = format!("{before_caret}{after_caret}");
    let input = |key: &'static str| {
        Node::new(Element::CodeInput { label: "Code input".into(), placeholder: String::new(), value: draft.clone(), disabled: false }).key(key)
    };
    let items = ["SELECT", "FROM"].map(|keyword| ext_ui::CodeSuggestion { label: keyword.into(), insert_text: keyword.into() });
    render(&wb, cx, EDITOR, &column([input("sql").child(Node::new(Element::CodeSuggestions { items: items.to_vec() })), input("generic")]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    let events = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    let modifier = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    let cursor_submit = format!("{modifier}-shift-enter");

    cx.simulate_keystrokes(format!("end {}", "shift-left ".repeat(after_caret.chars().count())).trim());
    cx.simulate_keystrokes(&cursor_submit);
    let event = serde_json::json!({"submit-at-cursor":{"path":["sql"],"text":draft,"cursor":before_caret.len()}});
    assert_eq!(events(cx).last().map(|emitted| serde_json::from_str::<serde_json::Value>(emitted).unwrap()), Some(event));

    cx.simulate_keystrokes(&format!("home {modifier}-enter"));
    let event = serde_json::json!({"submit":{"path":["sql"],"text":draft}});
    assert_eq!(events(cx).last().map(|emitted| serde_json::from_str::<serde_json::Value>(emitted).unwrap()), Some(event));
    cx.simulate_keystrokes("tab");
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("generic"));
    cx.simulate_keystrokes(&cursor_submit);
    assert_eq!(events(cx).iter().filter(|event| event.contains("\"submit-at-cursor\"")).count(), 1);
}

#[gpui::test]
fn code_input_line_edits_keep_the_reversed_sql_selection_and_undo_atomically(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "code-input-line-edits", true);
    open(&wb, cx, EDITOR);
    let original = "SELECT '😀'\nFROM café\nWHERE true";
    let generic = "SELECT is generic here";
    let code_field = |key: &'static str, value: &str| {
        Node::new(Element::CodeInput { label: "Code input".into(), placeholder: String::new(), value: value.into(), disabled: false }).key(key)
    };
    let items = ["SELECT", "FROM"].map(|keyword| ext_ui::CodeSuggestion { label: keyword.into(), insert_text: keyword.into() });
    let sql = code_field("sql", original).child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
    render(&wb, cx, EDITOR, &column([sql, code_field("generic", generic), button("next", "Next")]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    let read = |cx: &mut VisualTestContext, key| wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &[key])).unwrap();
    let focused = |cx: &mut VisualTestContext| wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window));
    let modifier = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    let copy = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(&format!("{modifier}-c"));
        cx.read_from_clipboard().and_then(|item| item.text()).unwrap()
    };

    let selected = "😀'\nFROM café\n";
    cx.simulate_keystrokes(format!("home down down {}", "shift-left ".repeat(selected.chars().count())).trim());
    cx.simulate_keystrokes(&format!("{modifier}-]"));
    assert_eq!(read(cx, "sql"), "    SELECT '😀'\n    FROM café\nWHERE true");
    assert_eq!(copy(cx), "😀'\n    FROM café\n", "the endpoint at the start of the third line excludes that line");
    cx.simulate_keystrokes(&format!("{modifier}-z"));
    assert_eq!(read(cx, "sql"), original, "one undo restores both lines");
    assert_eq!(copy(cx), selected);
    cx.simulate_keystrokes(&format!("{modifier}-] {modifier}-["));
    assert_eq!(read(cx, "sql"), original);

    let commented = "-- SELECT '😀'\n-- FROM café\nWHERE true";
    cx.simulate_keystrokes(&format!("{modifier}-/"));
    assert_eq!(read(cx, "sql"), commented);
    assert_eq!(copy(cx), "😀'\n-- FROM café\n");
    cx.simulate_keystrokes(&format!("{modifier}-/"));
    assert_eq!(read(cx, "sql"), original);
    cx.simulate_keystrokes(&format!("{modifier}-z"));
    assert_eq!(read(cx, "sql"), commented);
    cx.simulate_keystrokes("shift-left");
    assert_eq!(copy(cx), "'😀'\n-- FROM café\n", "the active endpoint is still at the start of the reversed selection");

    cx.simulate_keystrokes("home tab");
    assert_eq!(focused(cx).as_deref(), Some("generic"));
    cx.simulate_keystrokes(&format!("{modifier}-/ tab"));
    assert_eq!(read(cx, "generic"), generic);
    assert_eq!(focused(cx).as_deref(), Some("next"));
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).iter().all(|event| !event.contains("\"submit\"")));
}

#[gpui::test]
fn code_input_pointer_can_place_the_caret_and_select_across_sql_lines(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point, px};

    let (wb, cx) = setup(cx, "code-input-pointer-selection", true);
    open(&wb, cx, EDITOR);
    let input =
        Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: "SELECT é\nFROM orders".into(), disabled: false })
            .key("sql");
    render(&wb, cx, EDITOR, &column([input]));
    let read = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).unwrap();
    let viewport = cx.debug_bounds("extension-code-viewport").unwrap();
    let first_line = cx.debug_bounds("extension-code-line-0").unwrap();
    let line_end = point(viewport.right() - px(16.), first_line.center().y);
    cx.simulate_click(line_end, Modifiers::none());
    cx.simulate_input("x");
    cx.run_until_parked();
    assert_eq!(read(cx), "SELECT éx\nFROM orders", "the click positions the caret at the end of the first line");

    let second_line = cx.debug_bounds("extension-code-line-11").unwrap();
    let line_start = point(second_line.left() + px(1.), second_line.center().y);
    cx.simulate_mouse_down(line_end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(line_start, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(line_start, MouseButton::Left, Modifiers::none());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" });
    assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some("\n"));
    cx.simulate_input(" ");
    assert_eq!(read(cx), "SELECT éx FROM orders");
}

#[gpui::test]
fn code_completion_uses_the_caret_token_and_keeps_sql_submit(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "code-completion", true);
    open(&wb, cx, EDITOR);
    let items = [("public.orders", "public.orders"), ("public.order_items", "public.order_items"), ("ordering", "ordering "), ("SELECT", "SELECT")]
        .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
    let input =
        Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: "SELECT public.orer".into(), disabled: false })
            .key("sql")
            .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
    render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_error_for_test(EDITOR)), None);
    let read = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).unwrap();
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("end left left d");
    cx.run_until_parked();
    assert!(cx.debug_bounds("code-completion-item-1").is_some(), "qualified prefixes match two names");
    cx.simulate_keystrokes("down tab");
    assert_eq!(read(cx), "SELECT public.order_items", "Tab replaces the full token, including the suffix after the caret");
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("sql"));

    let select_all = if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" };
    cx.simulate_keystrokes(select_all);
    cx.simulate_keystrokes("o r d enter");
    assert_eq!(read(cx), "ordering ", "a direct prefix outranks schema-qualified suffix matches");

    cx.simulate_keystrokes(select_all);
    cx.simulate_keystrokes("o r d");
    let item = cx.debug_bounds("code-completion-item-1").unwrap().center();
    cx.simulate_mouse_down(item, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(item, gpui::MouseButton::Left, gpui::Modifiers::none());
    assert_eq!(read(cx), "public.orders", "the unqualified prefix also finds a catalog name, which can be clicked");

    cx.simulate_keystrokes(select_all);
    cx.simulate_keystrokes("s e l e c t enter");
    assert_eq!(read(cx), "select\n", "a complete keyword does not consume Enter");

    cx.simulate_keystrokes(select_all);
    cx.simulate_keystrokes("o r d down up escape enter");
    assert_eq!(read(cx), "ord\n", "Escape restores Enter as a newline");

    cx.simulate_keystrokes(select_all);
    cx.simulate_keystrokes("o r d");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" });
    assert_eq!(read(cx), "ord", "the submit shortcut keeps the SQL text verbatim");
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    assert_eq!(events.last().map(String::as_str), Some(r#"{"submit":{"path":["sql"],"text":"ord"}}"#));
    cx.simulate_keystrokes("tab");
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("next"));
}

#[gpui::test]
fn sql_completion_inserts_aliased_members_and_opens_on_ctrl_space(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "sql-alias-completion", true);
    open(&wb, cx, EDITOR);
    let statement = "SELECT o.amunt FROM public.orders AS o";
    let items = [("public.orders", r#""public"."orders""#), ("public.orders.amount", r#""amount""#)]
        .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
    let input = Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: statement.into(), disabled: false })
        .key("sql")
        .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
    render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    let to_prefix = format!("home {}", "right ".repeat("SELECT o.am".len()));
    cx.simulate_keystrokes(to_prefix.trim());
    cx.simulate_keystrokes("ctrl-space");
    cx.run_until_parked();
    assert!(cx.debug_bounds("code-completion-item-0").is_some());
    cx.simulate_keystrokes("tab");
    let read = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).unwrap();
    assert_eq!(read(cx), r#"SELECT o."amount" FROM public.orders AS o"#);

    let select_all = if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" };
    cx.simulate_keystrokes(select_all);
    cx.simulate_keystrokes("s e l e c t space a space f r o m space ctrl-space");
    cx.run_until_parked();
    assert!(cx.debug_bounds("code-completion-item-0").is_some());
    cx.simulate_keystrokes("tab");
    assert_eq!(read(cx), r#"select a from "public"."orders""#);
}

#[gpui::test]
fn sql_completion_opens_after_typing_a_relation_space(cx: &mut TestAppContext) {
    let items = [("SELECT", "SELECT"), ("FROM", "FROM"), ("public.orders", r#""public"."orders""#), ("public.orders.amount", r#""amount""#)]
        .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
    let cases = [
        ("sql-space-after-from", "SELECT * FROM", "", true),
        ("sql-space-after-join", "SELECT * FROM clients JOIN", "", true),
        ("sql-space-before-existing-relation", "SELECT * FROM", "existing AS e", false),
        ("sql-space-before-separated-relation", "SELECT * FROM", " existing AS e", false),
        ("sql-space-after-select", "SELECT", "", false),
        ("sql-space-after-where", "SELECT * FROM clients WHERE", "", false),
    ];
    for (fixture, prefix, suffix, opens_automatically) in cases {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let input =
            Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: format!("{prefix}{suffix}"), disabled: false })
                .key("sql")
                .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        cx.simulate_keystrokes(&format!("home {}space", "right ".repeat(prefix.len())));
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("code-completion-item-0").is_some(), opens_automatically, "{fixture}");

        let expected = if opens_automatically {
            cx.simulate_keystrokes("tab");
            format!(r#"{prefix} "public"."orders""#)
        } else if !suffix.is_empty() {
            cx.simulate_keystrokes("tab");
            format!("{prefix} {suffix}")
        } else {
            cx.simulate_keystrokes("ctrl-space");
            cx.run_until_parked();
            assert!(cx.debug_bounds("code-completion-item-0").is_some(), "{fixture} still supports explicit completion");
            format!("{prefix} ")
        };
        let actual = wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).unwrap();
        assert_eq!(actual, expected, "{fixture}");
    }
}

#[gpui::test]
fn sql_completion_qualifies_ambiguous_join_columns_from_the_keyboard(cx: &mut TestAppContext) {
    let items = [
        ("public.orders", r#""public"."orders""#),
        ("public.orders.id", r#""id""#),
        ("public.customers", r#""public"."customers""#),
        ("public.customers.id", r#""id""#),
    ]
    .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
    let prefix = "SELECT i";
    let relation = " FROM public.orders AS o JOIN public.customers AS c ON o.id = c.id";
    for (fixture, keys, expected_member) in [("sql-join-first-column", "tab", r#"o."id""#), ("sql-join-second-column", "down tab", r#"c."id""#)] {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let input = Node::new(Element::CodeInput {
            label: "SQL statement".into(),
            placeholder: String::new(),
            value: format!("{prefix}d_old{relation}"),
            disabled: false,
        })
        .key("sql")
        .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        render(&wb, cx, EDITOR, &column([input]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        cx.simulate_keystrokes(&format!("home {}ctrl-space", "right ".repeat(prefix.len())));
        cx.run_until_parked();
        assert!(cx.debug_bounds("code-completion-item-0").is_some(), "{fixture}");
        assert!(cx.debug_bounds("code-completion-item-1").is_some(), "{fixture}");
        assert!(cx.debug_bounds("code-completion-item-2").is_none(), "{fixture}");

        cx.simulate_keystrokes(keys);
        let actual = wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).unwrap();
        assert_eq!(actual, format!("SELECT {expected_member}{relation}"), "{fixture}");
    }
}

#[gpui::test]
fn sql_completion_inserts_function_calls_only_in_expression_positions(cx: &mut TestAppContext) {
    let items = [
        ("COALESCE(value, fallback)", "COALESCE"),
        ("DATE_TRUNC(precision, timestamp)", "DATE_TRUNC"),
        ("public.coalesced", r#""public"."coalesced""#),
        ("public.coalesced.coalesced_value", r#""coalesced_value""#),
    ]
    .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
    let cases = [
        ("sql-function-tab", "SELECT dat", "", "SELECT DATE_TRUNC(", false),
        ("sql-function-click", "SELECT dat", "", "SELECT DATE_TRUNC(", true),
        ("sql-function-existing-paren", "SELECT coa", "lexce(value, 0)", "SELECT COALESCE(value, 0)", false),
        ("sql-function-from", "SELECT * FROM coa", "", r#"SELECT * FROM "public"."coalesced""#, false),
        ("sql-function-qualified", "SELECT o.coa", " FROM public.coalesced AS o", r#"SELECT o."coalesced_value" FROM public.coalesced AS o"#, false),
    ];
    for (fixture, prefix, suffix, expected, click_completion) in cases {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let input =
            Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: format!("{prefix}{suffix}"), disabled: false })
                .key("sql")
                .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        cx.simulate_keystrokes(&format!("home {}ctrl-space", "right ".repeat(prefix.len())));
        cx.run_until_parked();
        let item = cx.debug_bounds("code-completion-item-0").expect("matching suggestion").center();
        if matches!(fixture, "sql-function-from" | "sql-function-qualified") {
            assert!(cx.debug_bounds("code-completion-item-1").is_none(), "{fixture} should suppress function suggestions");
        }
        if click_completion {
            cx.simulate_click(item, gpui::Modifiers::none());
        } else {
            cx.simulate_keystrokes("tab");
        }
        assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).as_deref(), Some(expected), "{fixture}");
    }
}

#[gpui::test]
fn sql_completion_uses_write_targets_from_the_keyboard(cx: &mut TestAppContext) {
    let items = [("sales.orders", r#""sales"."orders""#), ("sales.orders.total", r#""total""#), ("sales.buyers.total_spent", r#""total_spent""#)]
        .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
    let cases = [
        ("sql-update-target", "UPDATE sales.or", "ders_old SET total = 3", r#"UPDATE "sales"."orders" SET total = 3"#),
        ("sql-insert-target", "INSERT INTO sales.or", "ders_old VALUES (3)", r#"INSERT INTO "sales"."orders" VALUES (3)"#),
        ("sql-update-column", "UPDATE sales.orders AS o SET total = 3 WHERE o.to", "_old = 2", r#"UPDATE sales.orders AS o SET total = 3 WHERE o."total" = 2"#),
    ];
    for (fixture, prefix, suffix, expected) in cases {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let input =
            Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: format!("{prefix}{suffix}"), disabled: false })
                .key("sql")
                .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        render(&wb, cx, EDITOR, &column([input]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        cx.simulate_keystrokes(&format!("home {}ctrl-space", "right ".repeat(prefix.len())));
        cx.run_until_parked();
        assert!(cx.debug_bounds("code-completion-item-0").is_some(), "{fixture}");
        assert!(cx.debug_bounds("code-completion-item-1").is_none(), "{fixture}");
        cx.simulate_keystrokes("tab");
        assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).as_deref(), Some(expected), "{fixture}");
    }
}

#[gpui::test]
fn sql_completion_resolves_postgres_search_path_hints_from_the_keyboard(cx: &mut TestAppContext) {
    for (fixture, relation, expected) in [("sql-search-path", "orders", "total_current"), ("sql-explicit-schema", "archive.orders", "total_archived")] {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let items = [
            ("orders", r#""public"."orders""#),
            ("archive.orders", r#""archive"."orders""#),
            ("public.orders", r#""public"."orders""#),
            ("archive.orders.total_archived", r#""total_archived""#),
            ("public.orders.total_current", r#""total_current""#),
        ]
        .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
        let before = "SELECT o.to";
        let remainder = format!(" FROM {relation} AS o");
        let input =
            Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: format!("{before}{remainder}"), disabled: false })
                .key("sql")
                .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        cx.simulate_keystrokes(format!("home {}ctrl-space", "right ".repeat(before.len())).as_str());
        cx.run_until_parked();
        assert!(cx.debug_bounds("code-completion-item-0").is_some(), "{fixture}");
        assert!(cx.debug_bounds("code-completion-item-1").is_none(), "{fixture}");
        cx.simulate_keystrokes("tab");
        assert_eq!(
            wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).as_deref(),
            Some(format!(r#"SELECT o."{expected}"{remainder}"#).as_str()),
            "{fixture}"
        );
    }
}

#[gpui::test]
fn sql_completion_resolves_comma_separated_sources_from_the_keyboard(cx: &mut TestAppContext) {
    let cases = [
        (
            "sql-comma-base-source",
            "SELECT p.t",
            "tle FROM public.buyers AS b, public.purchases AS p",
            "o",
            r#"SELECT p."total" FROM public.buyers AS b, public.purchases AS p"#,
        ),
        (
            "sql-comma-derived-source",
            "SELECT s.rec",
            "pt FROM public.buyers AS b, (SELECT COUNT(*) AS receipt_count FROM public.purchases) AS s",
            "e",
            "SELECT s.receipt_count FROM public.buyers AS b, (SELECT COUNT(*) AS receipt_count FROM public.purchases) AS s",
        ),
    ];
    for (fixture, prefix, suffix, key, expected) in cases {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let items = [
            ("public.buyers", r#""public"."buyers""#),
            ("public.purchases", r#""public"."purchases""#),
            ("public.buyers.town", r#""town""#),
            ("public.buyers.receipt_contact", r#""receipt_contact""#),
            ("public.purchases.total", r#""total""#),
        ]
        .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
        let input =
            Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: format!("{prefix}{suffix}"), disabled: false })
                .key("sql")
                .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        cx.simulate_keystrokes(&format!("home {}{key}", "right ".repeat(prefix.len())));
        cx.run_until_parked();
        assert!(cx.debug_bounds("code-completion-item-0").is_some(), "{fixture} should suggest the column on typing");
        assert!(cx.debug_bounds("code-completion-item-1").is_none(), "{fixture} should exclude columns from the first source");
        cx.simulate_keystrokes("tab");
        assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).as_deref(), Some(expected), "{fixture}");
        assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("sql"));
    }
}

#[gpui::test]
fn sql_completion_replaces_quoted_alias_members_from_the_keyboard(cx: &mut TestAppContext) {
    for (fixture, quote, column_name) in [("sql-double-quoted-member", '"', "amount due"), ("sql-backtick-member", '`', "amount")] {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let prefix = format!("SELECT {quote}o{quote}.{quote}am");
        let after_member = format!(" FROM sales.orders AS {quote}o{quote}");
        let statement = format!("{prefix}nt{quote}{after_member}");
        let items = vec![
            ext_ui::CodeSuggestion { label: "sales.orders".into(), insert_text: format!("{quote}sales{quote}.{quote}orders{quote}") },
            ext_ui::CodeSuggestion { label: "archive.orders.amortization".into(), insert_text: format!("{quote}amortization{quote}") },
            ext_ui::CodeSuggestion { label: format!("sales.orders.{column_name}"), insert_text: format!("{quote}{column_name}{quote}") },
        ];
        let input = Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: statement, disabled: false })
            .key("sql")
            .child(Node::new(Element::CodeSuggestions { items }));
        render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        cx.simulate_keystrokes(&format!("home {}o", "right ".repeat(prefix.len())));
        cx.run_until_parked();
        assert!(cx.debug_bounds("code-completion-item-0").is_some(), "{fixture} should suggest a column before the closing quote");
        assert!(cx.debug_bounds("code-completion-item-1").is_none(), "{fixture} should exclude the other schema's column");

        cx.simulate_keystrokes("tab");
        let read = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).unwrap();
        let completed = format!("SELECT {quote}o{quote}.{quote}{column_name}{quote}");
        assert_eq!(read(cx), format!("{completed}{after_member}"), "{fixture}");
        assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("sql"));
        cx.simulate_keystrokes("space");
        assert_eq!(read(cx), format!("{completed} {after_member}"), "{fixture} should leave the caret after the closing quote");
    }
}

#[gpui::test]
fn sql_completion_replaces_only_the_table_after_a_quoted_schema(cx: &mut TestAppContext) {
    for (fixture, statement, insert_text, expected) in [
        ("sql-quoted-schema", r#"SELECT * FROM "sales".ordold"#, r#""sales"."orders""#, r#"SELECT * FROM "sales"."orders""#),
        ("sql-backtick-schema", "SELECT * FROM t JOIN `sales`.ordold", "`sales`.`orders`", "SELECT * FROM t JOIN `sales`.`orders`"),
    ] {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let items = [("other.orders", r#""other"."orders""#), ("sales.orders", insert_text), ("ORDER BY", "ORDER BY")]
            .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
        let input = Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: statement.into(), disabled: false })
            .key("sql")
            .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        cx.simulate_keystrokes("end left left left ctrl-space");
        cx.run_until_parked();
        assert!(cx.debug_bounds("code-completion-item-0").is_some());
        assert!(cx.debug_bounds("code-completion-item-1").is_none());
        cx.simulate_keystrokes("tab");
        assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"])).as_deref(), Some(expected));
    }
}

#[gpui::test]
fn sql_completion_uses_local_cte_and_derived_columns_from_the_keyboard(cx: &mut TestAppContext) {
    let cases = [
        (
            "sql-cte-completion",
            r#"WITH recent(order_id, "total") AS (SELECT order_id, total FROM orders) SELECT r.to FROM recent AS r"#,
            " FROM recent",
            r#""orders""#,
            r#"WITH recent(order_id, "total") AS (SELECT order_id, total FROM orders) SELECT r."total" FROM recent AS r"#,
        ),
        (
            "sql-derived-completion",
            "SELECT d. FROM (SELECT SUM(amount) AS `total` FROM orders) AS d",
            " FROM (",
            "`orders`",
            "SELECT d.`total` FROM (SELECT SUM(amount) AS `total` FROM orders) AS d",
        ),
    ];

    for (fixture, statement, next_clause, relation, expected) in cases {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let input = Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: statement.into(), disabled: false })
            .key("sql")
            .child(Node::new(Element::CodeSuggestions { items: vec![ext_ui::CodeSuggestion { label: "orders".into(), insert_text: relation.into() }] }));
        render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        let caret = statement.find(next_clause).expect("completion point before the relation");
        let move_to_caret = format!("home {}", "right ".repeat(caret));
        cx.simulate_keystrokes(move_to_caret.trim());
        cx.simulate_keystrokes("ctrl-space");
        cx.run_until_parked();
        assert!(cx.debug_bounds("code-completion-item-0").is_some(), "{fixture} should suggest a local column");
        cx.simulate_keystrokes("tab");
        let actual = wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"]));
        assert_eq!(actual.as_deref(), Some(expected), "{fixture}");
        assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("sql"));
    }
}

#[gpui::test]
fn sql_completion_resolves_wildcard_columns_from_the_active_source(cx: &mut TestAppContext) {
    const ITEMS: [&str; 3] = ["code-completion-item-0", "code-completion-item-1", "code-completion-item-2"];
    let cases = [
        (
            "sql-cte-wildcard",
            "WITH recent AS (SELECT * FROM public.orders) SELECT r.am FROM recent r",
            " FROM recent",
            r#"WITH recent AS (SELECT * FROM public.orders) SELECT r."amount" FROM recent r"#,
            1,
        ),
        (
            "sql-derived-wildcard",
            "SELECT q. FROM (SELECT o.* FROM public.orders AS o) AS q",
            " FROM (",
            r#"SELECT q."amount" FROM (SELECT o.* FROM public.orders AS o) AS q"#,
            2,
        ),
    ];

    for (fixture, statement, next_clause, expected, candidates) in cases {
        let (wb, cx) = setup(cx, fixture, true);
        open(&wb, cx, EDITOR);
        let items = [
            ("archive.orders.amendment", r#""amendment""#),
            ("public.customers.ambiguity", r#""ambiguity""#),
            ("public.orders", r#""public"."orders""#),
            ("public.orders.amount", r#""amount""#),
            ("public.orders.status", r#""status""#),
        ]
        .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
        let input = Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: statement.into(), disabled: false })
            .key("sql")
            .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        render(&wb, cx, EDITOR, &column([input, button("next", "Next")]));
        wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
        let caret = statement.find(next_clause).expect("completion point before the outer FROM clause");
        cx.simulate_keystrokes(format!("home {}ctrl-space", "right ".repeat(caret)).as_str());
        cx.run_until_parked();
        assert!(cx.debug_bounds(ITEMS[candidates - 1]).is_some(), "{fixture} should suggest the source columns");
        assert!(cx.debug_bounds(ITEMS[candidates]).is_none(), "{fixture} should exclude unrelated columns");

        cx.simulate_keystrokes("tab");
        let read = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_text_for_test(EDITOR, &["sql"]));
        assert_eq!(read(cx).as_deref(), Some(expected), "{fixture}");
        assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("sql"));
        cx.simulate_keystrokes("space");
        assert_eq!(read(cx).unwrap(), expected.replacen(next_clause, &format!(" {next_clause}"), 1), "{fixture} keeps the caret after the column");
    }
}

#[gpui::test]
fn table_gives_plan_details_more_width_than_short_identifiers(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "plan-columns", true);
    open(&wb, cx, EDITOR);
    let rows = (0..48).map(|i| {
        let detail = if i == 47 { "SEARCH customers USING INTEGER PRIMARY KEY (rowid=?)" } else { "SCAN orders" };
        Node::new(Element::Row { gap: Space(0), pad: Space(0) }).key(format!("row{i}").as_str()).children([
            text(&i.to_string()),
            text("0"),
            text("216"),
            text(detail),
        ])
    });
    let table = Node::new(Element::Table {
        label: "Estimated query plan".into(),
        columns: ["id", "parent", "notused", "detail"].map(str::to_string).to_vec(),
        selection: Selection::None,
        row_actions: Vec::new(),
    })
    .key("plan")
    .children(rows);
    render(&wb, cx, EDITOR, &table);
    let check_alignment = |cx: &mut VisualTestContext| {
        let id = cx.debug_bounds("ext-view-0:r:header:0").unwrap();
        let detail = cx.debug_bounds("ext-view-0:r:header:3").unwrap();
        let cell = cx.debug_bounds("ext-view-0:r:cell:0:3").unwrap();
        assert_eq!(id.size.width, gpui::px(116.));
        assert_eq!((detail.left(), detail.size.width), (cell.left(), cell.size.width));
        detail
    };
    let wide = check_alignment(cx).size.width;
    assert!(wide > gpui::px(400.));
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(800.)));
    cx.run_until_parked();
    let narrow = check_alignment(cx).size.width;
    assert!(narrow > gpui::px(130.) && narrow < wide);
}

#[gpui::test]
fn table_scrolls_wide_columns_together_with_a_sticky_header(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, ScrollDelta, ScrollWheelEvent, point, px, size};

    let (wb, cx) = setup(cx, "wide-table", true);
    open(&wb, cx, EDITOR);
    let columns: Vec<_> = (0..14).map(|i| format!("Field {i}")).collect();
    let rows = (0..240)
        .map(|i| Node::new(Element::Row { gap: Space(0), pad: Space(0) }).key(format!("r{i}").as_str()).children(columns.iter().map(|label| text(label))));
    render(
        &wb,
        cx,
        EDITOR,
        &Node::new(Element::Table { label: "Query results".into(), columns: columns.clone(), selection: Selection::One, row_actions: Vec::new() })
            .key("data")
            .children(rows),
    );
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_error_for_test(EDITOR)), None);

    const HEADER: &str = "ext-view-0:r:header:0";
    const FIRST_CELL: &str = "ext-view-0:r:cell:0:0";
    const LAST_ROW_CELL: &str = "ext-view-0:r:cell:239:0";
    const SCROLLBAR: &str = "ext-view-0:r:table-scrollbar";
    let header = cx.debug_bounds(HEADER).expect("first header cell");
    let row = cx.debug_bounds(FIRST_CELL).expect("first body cell");
    assert!(header.size.width >= px(116.));
    assert_eq!((header.left(), header.size.width), (row.left(), row.size.width));
    assert!(header.bottom() <= row.top());

    let scroll_at = point(row.left() + px(16.), row.top() + px(8.));
    cx.simulate_event(ScrollWheelEvent { position: scroll_at, delta: ScrollDelta::Pixels(point(-px(180.), px(0.))), ..Default::default() });
    cx.run_until_parked();
    let shifted = cx.debug_bounds(HEADER).unwrap();
    let row = cx.debug_bounds(FIRST_CELL).unwrap();
    assert!(shifted.left() < header.left());
    assert_eq!((shifted.left(), shifted.size.width), (row.left(), row.size.width));

    cx.simulate_event(ScrollWheelEvent { position: scroll_at, delta: ScrollDelta::Pixels(point(px(0.), -px(12.))), ..Default::default() });
    cx.run_until_parked();
    assert!(cx.debug_bounds(FIRST_CELL).unwrap().top() < row.top());
    assert_eq!(cx.debug_bounds(HEADER), Some(shifted));

    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("left");
    assert!(cx.debug_bounds(HEADER).unwrap().left() > shifted.left());
    cx.simulate_keystrokes("right");
    assert_eq!(cx.debug_bounds(HEADER), Some(shifted));

    let track = cx.debug_bounds(SCROLLBAR).expect("wide table has a scrollbar");
    assert_eq!(track.size.height, px(12.));
    let grab = point(track.center().x, track.center().y);
    let drop = point(track.right() - px(1.), track.top() - px(20.));
    let modifiers = Modifiers::none();
    cx.simulate_mouse_down(grab, MouseButton::Left, modifiers);
    assert_eq!(cx.debug_bounds(HEADER), Some(shifted), "pressing the thumb preserves the scroll position");
    cx.simulate_mouse_move(drop, Some(MouseButton::Left), modifiers);
    cx.simulate_mouse_up(drop, MouseButton::Left, modifiers);
    cx.run_until_parked();
    let shifted_again = cx.debug_bounds(HEADER).unwrap();
    assert!(shifted_again.left() < shifted.left(), "dragging the thumb follows the pointer outside the track");
    cx.simulate_mouse_move(grab, Some(MouseButton::Left), modifiers);
    assert_eq!(cx.debug_bounds(HEADER), Some(shifted_again), "releasing the thumb ends the drag");

    let start_of_track = point(track.left() + px(1.), track.center().y);
    cx.simulate_mouse_down(start_of_track, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(start_of_track, MouseButton::Left, modifiers);
    assert_eq!(cx.debug_bounds(HEADER), Some(header), "clicking the start of the track jumps to the first column");
    let end_of_track = point(track.right() - px(1.), track.center().y);
    cx.simulate_mouse_down(end_of_track, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(end_of_track, MouseButton::Left, modifiers);
    let shifted_again = cx.debug_bounds(HEADER).unwrap();
    assert!(shifted_again.left() < header.left(), "clicking the end of the track jumps to the far columns");

    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    let last = cx.debug_bounds(LAST_ROW_CELL).expect("keyboard navigation brought the last row into view");
    assert_eq!(cx.debug_bounds(HEADER), Some(shifted_again), "the header stays put when rows move vertically");
    assert_eq!((shifted_again.left(), shifted_again.size.width), (last.left(), last.size.width));
    assert!(wb.read_with(cx, |wb, _| wb.ext_view_built_rows_for_test())["data"] < 60);
    cx.simulate_keystrokes("space");
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    assert_eq!(events.last().map(String::as_str), Some(r#"{"select":{"path":["data"],"rows":["r239"]}}"#));

    cx.simulate_resize(size(px(2400.), px(800.)));
    cx.run_until_parked();
    let widened = cx.debug_bounds(HEADER).unwrap();
    let last = cx.debug_bounds(LAST_ROW_CELL).unwrap();
    assert_eq!(cx.debug_bounds(SCROLLBAR).unwrap().size.height, px(0.), "fitted columns need no scrollbar");
    assert_eq!(widened.left(), header.left(), "the horizontal offset clamps when the columns fit");
    assert!(widened.size.width > header.size.width);
    assert_eq!((widened.left(), widened.size.width), (last.left(), last.size.width));
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("data"));
}

#[gpui::test]
fn table_many_select_sends_noncontiguous_rows_and_toggles_them_off(cx: &mut TestAppContext) {
    let (wb, cx) = setup_api_1_4(cx, "table-many-selection");
    open(&wb, cx, EDITOR);
    let rows = ["r0", "r1", "r2", "r3"].map(|key| Node::new(Element::Row { gap: Space(0), pad: Space(0) }).key(key).child(text(key)));
    let table = Node::new(Element::Table { label: "Query results".into(), columns: vec!["Id".into()], selection: Selection::Many, row_actions: Vec::new() })
        .key("data")
        .children(rows);
    render(&wb, cx, EDITOR, &column([table, button("after-rows", "Next")]));
    // Escape on the table, with nothing in it to take Escape, is the view's `cancel` (counted apart).
    let events = |cx: &mut VisualTestContext| {
        wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).into_iter().filter(|e| !e.starts_with(r#"{"cancel""#)).collect::<Vec<_>>()
    };
    let focused = |cx: &mut VisualTestContext| wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window));

    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    assert_eq!(focused(cx).as_deref(), Some("data"));
    cx.simulate_keystrokes("space down down");
    assert_eq!(events(cx), [r#"{"select":{"path":["data"],"rows":["r0"]}}"#], "arrow movement leaves selection alone");
    cx.simulate_keystrokes("space");
    assert_eq!(events(cx).last().map(String::as_str), Some(r#"{"select":{"path":["data"],"rows":["r0","r2"]}}"#));

    cx.simulate_resize(gpui::size(gpui::px(680.), gpui::px(640.)));
    cx.run_until_parked();
    assert_eq!(focused(cx).as_deref(), Some("data"));
    cx.simulate_keystrokes("space");
    assert_eq!(events(cx).last().map(String::as_str), Some(r#"{"select":{"path":["data"],"rows":["r0"]}}"#));

    let fourth = cx.debug_bounds("ext-view-0:r.0:cell:3:0").expect("fourth row's first cell").center();
    let modifiers = gpui::Modifiers { platform: cfg!(target_os = "macos"), control: !cfg!(target_os = "macos"), ..Default::default() };
    cx.simulate_click(fourth, modifiers);
    cx.simulate_keystrokes("escape tab");
    assert_eq!(focused(cx).as_deref(), Some("after-rows"));
    assert_eq!(cancels(&wb, cx), [r#"{"cancel":{"path":["data"]}}"#]);
    assert_eq!(events(cx).last().map(String::as_str), Some(r#"{"select":{"path":["data"],"rows":["r0","r3"]}}"#));

    cx.simulate_keystrokes("shift-tab enter space");
    assert_eq!(focused(cx).as_deref(), Some("data"));
    assert_eq!(
        &events(cx)[3..],
        [r#"{"select":{"path":["data"],"rows":["r0","r3"]}}"#, r#"{"select":{"path":["data"],"rows":["r3"]}}"#, r#"{"select":{"path":["data"],"rows":[]}}"#,],
        "modifier click toggles; Enter replaces, and Space deselects the last row"
    );
}

#[gpui::test]
fn ten_thousand_rows_build_only_the_rows_on_screen(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "rows", true);
    open(&wb, cx, EDITOR);
    let rows = (0..10_000).map(|i| text(&format!("row {i}")).key(format!("r{i}").as_str()));
    let list = Node::new(Element::List { label: "Rows".into(), selection: Selection::One }).key("rows").children(rows);
    render(&wb, cx, EDITOR, &column([Node::new(Element::Heading { text: "Big".into(), level: 2 }), list]));
    let built = wb.read_with(cx, |wb, _| wb.ext_view_built_rows_for_test())["rows"];
    assert!(built > 0 && built < 100, "{built} rows were built for one screen");
    // The keyboard walks the list; every keystroke is one frame of on-screen rows.
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window)).as_deref(), Some("rows"));
    let start = Instant::now();
    let keys = 60;
    for _ in 0..keys {
        cx.simulate_keystrokes("pagedown");
        cx.run_until_parked();
    }
    let per_key = start.elapsed() / keys;
    let built = wb.read_with(cx, |wb, _| wb.ext_view_built_rows_for_test())["rows"];
    assert!(built < 100, "{built} rows were built after scrolling");
    // Generous for debug builds on shared CI machines; a frame that walked all 10k rows would take far longer.
    assert!(per_key < Duration::from_millis(250), "keystroke to frame took {per_key:?}");
    cx.simulate_keystrokes("space");
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    assert_eq!(events.last().map(String::as_str), Some(r#"{"select":{"path":["rows"],"rows":["r600"]}}"#), "{events:?}");
}

#[gpui::test]
fn every_element_is_reachable_by_keyboard_and_announced(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "access", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &every_element());
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_error_for_test(EDITOR)), None);
    // Tab goes through every interactive element once, in order.
    let order = wb.read_with(cx, |wb, _| wb.ext_view_focus_order_for_test(EDITOR));
    assert_eq!(order, ["deploy", "name", "preview", "region", "recent", "projects", "builds", "dash", "connect"]);
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    let mut seen = Vec::new();
    for _ in 0..order.len() {
        let now = wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(EDITOR, window));
        seen.push(now.unwrap_or_default());
        cx.simulate_keystrokes("tab");
    }
    assert_eq!(seen, order, "Tab order");
    // Each element is announced with its role and label.
    let nodes = wb.update_in(cx, |wb, window, _| wb.ext_view_access_for_test(window));
    let has = |role: &str, label: &str| nodes.iter().any(|(r, l, _)| r.starts_with(role) && l.contains(label));
    for (role, label) in [
        ("Group", "Board, by you"),
        ("Heading", "Deployments"),
        ("Alert", "Token expires soon"),
        ("Image", "Live"),
        ("Label", "Production"),
        ("Status", "ready"),
        ("Image", "Logo"),
        ("Button", "Deploy"),
        ("TextInput", "Name"),
        ("CheckBox", "Preview only"),
        ("ComboBox", "Region"),
        ("List", "Recent"),
        ("ListItem", "two"),
        ("Tree", "Projects"),
        ("TreeItem", "docs"),
        ("Button", "Load more"),
        ("Table", "Builds"),
        ("Row", "b1, ok"),
        ("Cell", "ok"),
        ("ProgressIndicator", "Uploading"),
        ("Document", "Notes"),
        ("Code", "fn main"),
        ("DescriptionList", "Region: fra1"),
        ("Link", "Dashboard"),
        ("Separator", ""),
        ("Group", "No deployments"),
        ("Button", "Connect"),
    ] {
        assert!(has(role, label), "no {role} “{label}” in {nodes:#?}");
    }
    // Keys act on what has the keyboard: Space ticks the checkbox, Down picks the next region, Right opens a tree item.
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("tab tab");
    press(cx, "space");
    cx.simulate_keystrokes("tab down tab tab right");
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    for e in [r#"{"change":{"path":["preview"],"value":{"checked":false}}}"#, r#"{"change":{"path":["region"],"value":{"choice":"iad"}}}"#] {
        assert!(events.iter().any(|x| x == e), "{e} not in {events:?}");
    }
    // Right opened "web"; below it "api", then "docs", which has no children yet but a `more` token: opening it asks
    // for its first page.
    cx.simulate_keystrokes("down down right");
    let events = wb.read_with(cx, |wb, _| wb.ext_view_events_for_test());
    assert!(events.iter().any(|x| x == r#"{"expand":{"path":["projects"],"item":"docs","page":""}}"#), "{events:?}");
}

#[gpui::test]
fn a_theme_change_redraws_views_without_asking_the_extension(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "theme", true);
    open(&wb, cx, SIDE);
    render(&wb, cx, SIDE, &every_element());
    let drawn = |wb: &Entity<Workbench>, cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.ext_view_drawn_with_for_test());
    let before = drawn(&wb, cx);
    let other = if before == theme::DARK.bg { theme::LIGHT } else { theme::DARK };
    let (renders, events) = wb.read_with(cx, |wb, _| (wb.ext_view_renders_for_test(), wb.ext_view_events_for_test().len()));
    cx.update(|window, cx| {
        cx.set_global(ActiveTheme(other));
        window.refresh();
    });
    cx.run_until_parked();
    assert_eq!(drawn(&wb, cx), other.bg, "the view was drawn again with the new theme");
    assert_eq!(
        wb.read_with(cx, |wb, _| (wb.ext_view_renders_for_test(), wb.ext_view_events_for_test().len())),
        (renders, events),
        "and the extension was not asked"
    );
}

#[gpui::test]
fn an_extension_cannot_cover_or_replace_the_consent_sheet(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "consent", true);
    // A sidebar and a bottom view are open and drawn.
    open(&wb, cx, SIDE);
    open(&wb, cx, BOTTOM);
    render(&wb, cx, SIDE, &every_element());
    render(&wb, cx, BOTTOM, &every_element());
    // Another package waits on the consent sheet.
    let src = config_dir("consent-src");
    std::fs::write(
        src.join("codeyard-extension.toml"),
        "[extension]\nid = \"you.night\"\nversion = \"1.0.0\"\nname = \"Night\"\nlicense = \"MIT\"\n[[themes]]\nlabel = \"Night\"\npath = \"t.json\"\n",
    )
    .unwrap();
    std::fs::write(src.join("t.json"), r##"{"name":"x","colors":{"editor.background":"#101418"}}"##).unwrap();
    let path = src.to_string_lossy().to_string();
    wb.update_in(cx, |wb, window, cx| wb.review_extension_for_test(&path, false, window, cx));
    cx.run_until_parked();
    let focus = wb.update_in(cx, |wb, window, _| wb.consent_for_test(window)).expect("the sheet is shown").3;
    // The extension opens its editor view, draws all its views again and asks for the keyboard: the sheet stays in
    // front, keeps the keyboard, and no view's frame overlaps it.
    open(&wb, cx, EDITOR);
    for id in [SIDE, BOTTOM, EDITOR] {
        render(&wb, cx, id, &every_element());
    }
    wb.update_in(cx, |wb, window, cx| {
        wb.ext_view_invalidate_for_test("you.probe", "counter", window, cx);
        wb.focus_ext_view_for_test(SIDE, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.page_for_test()), Some(("extension", true)), "the consent page is still in front");
    assert_eq!(wb.update_in(cx, |wb, window, _| wb.consent_for_test(window)).unwrap().3, focus, "and keeps the keyboard");
    let sheet = cx.debug_bounds("container-button-Install").expect("Install is drawn");
    let cancel = cx.debug_bounds("container-button-Cancel").expect("Cancel is drawn");
    let frames: Vec<_> = ["ext-view-0", "ext-view-1", "ext-view-2"].into_iter().filter_map(|sel| cx.debug_bounds(sel)).collect();
    assert!(frames.len() >= 2, "the sidebar and bottom views are drawn");
    for f in frames {
        assert!(!f.intersects(&sheet) && !f.intersects(&cancel), "a view frame {f:?} overlaps the sheet");
    }
    // The buttons still take the click.
    cx.simulate_click(cancel.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(wb.update_in(cx, |wb, window, _| wb.consent_for_test(window)).is_none(), "Cancel answered the sheet");
}

/// codeyard-exthost runs the probe: opening its view starts it with `view:counter`, its tree is drawn, a click goes back
/// as `ui-event`, and its `ui.invalidate` draws the new count.
#[gpui::test]
fn a_real_extension_draws_its_view_and_hears_clicks(cx: &mut TestAppContext) {
    if !crate::ext_runtime::code_runs_for_test() {
        return;
    }
    let (wb, cx) = setup(cx, "probe", false);
    open(&wb, cx, SIDE);
    let wait = |cx: &mut VisualTestContext, want: &str| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            cx.run_until_parked();
            if wb.read_with(cx, |wb, _| wb.ext_view_texts_for_test(SIDE)).iter().any(|t| t == want) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for “{want}”; error: {:?}", wb.read_with(cx, |wb, _| wb.ext_view_error_for_test(SIDE)));
    };
    wait(cx, "counter: 0 clicks");
    assert!(cx.debug_bounds("ext-view-publisher-0").is_some(), "the view is drawn with its publisher");
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(SIDE, window, cx));
    press(cx, "enter");
    wait(cx, "counter: 1 clicks");
}

fn button_with(key: &str, label: &str, tone: Tone, disabled: bool) -> Node {
    Node::new(Element::Button { label: label.into(), icon: None, tone, disabled, hint: None, selected: false }).key(key)
}

fn focused(wb: &Entity<Workbench>, cx: &mut VisualTestContext, id: &str) -> Option<String> {
    let id = id.to_string();
    wb.update_in(cx, |wb, window, _| wb.ext_view_focused_for_test(&id, window))
}

/// Busy disables Run while it has the keyboard: it keeps it, and keeps it when Run comes back. Tab and Shift+Tab
/// still skip a disabled control.
#[gpui::test]
fn a_focused_button_keeps_focus_when_it_goes_disabled_and_after(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "disabled-focus", true);
    open(&wb, cx, EDITOR);
    let view = |run_disabled| column([button("first", "First"), button_with("run", "Run", Tone::Accent, run_disabled), button("stop", "Stop")]);
    render(&wb, cx, EDITOR, &view(false));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("run"));
    render(&wb, cx, EDITOR, &view(true));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("run"), "a control that goes disabled keeps the keyboard");
    press(cx, "enter");
    press(cx, "space");
    assert!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).is_empty(), "a disabled button does nothing");
    render(&wb, cx, EDITOR, &view(false));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("run"), "and still has it when it is enabled again");
    render(&wb, cx, EDITOR, &view(true));
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("stop"), "Tab moves on to the next enabled control");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("first"), "Shift+Tab skips the disabled one");
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_focus_order_for_test(EDITOR)), ["first", "stop"]);
    // A click on the disabled button neither acts nor takes the keyboard.
    let run = (0..3).find_map(|tag| cx.debug_bounds(Box::leak(format!("ext-view-{tag}:button:run").into_boxed_str()))).expect("Run is drawn");
    cx.simulate_click(run.center(), gpui::Modifiers::none());
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("first"));
    assert!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).is_empty());
}

/// A disabled text input stays the same field: its text, caret and selection stay, it keeps the keyboard, and the text
/// can be selected and copied but not changed.
#[gpui::test]
fn a_disabled_input_keeps_its_text_and_focus(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "disabled-input", true);
    open(&wb, cx, EDITOR);
    let view = |disabled| {
        column([
            Node::new(Element::TextInput { label: "Name".into(), placeholder: String::new(), value: "web".into(), multiline: false, disabled, hint: None })
                .key("name"),
            button("go", "Go"),
        ])
    };
    render(&wb, cx, EDITOR, &view(false));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    let field = wb.read_with(cx, |wb, _| wb.ext_view_field_for_test(EDITOR, &["name"])).expect("a field");
    render(&wb, cx, EDITOR, &view(true));
    let now = wb.read_with(cx, |wb, _| wb.ext_view_field_for_test(EDITOR, &["name"])).expect("still a field");
    assert_eq!(now.entity_id(), field.entity_id(), "the same field, not static text");
    assert!(field.read_with(cx, |f, _| f.is_read_only()));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("name"));
    cx.simulate_keystrokes("end x backspace backspace");
    cx.simulate_input("typed");
    assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "web", "a disabled field is read-only");
    cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("web"), "its text can be selected and copied");
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_focus_order_for_test(EDITOR)), ["go"]);
    render(&wb, cx, EDITOR, &view(false));
    assert!(!field.read_with(cx, |f, _| f.is_read_only()));
    cx.simulate_keystrokes("end s");
    assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "webs", "enabled again, it edits");
}

/// A primary (accent) button, plain or selected, in every bundled theme: the label stays readable on the fill, and the
/// focus ring is doubled, an inner edge that stands out from the fill and an outer one that stands out from the page.
#[test]
fn the_focus_ring_of_an_accent_button_differs_from_its_fill_in_every_theme() {
    use theme::themes::contrast;
    let themes = theme::themes::builtin();
    assert!(themes.len() >= 20, "every bundled theme: {}", themes.len());
    for t in themes {
        let p = t.palette;
        for selected in [false, true] {
            let (fill, label, hover, inner, outer) = Workbench::ext_view_button_look_for_test(&p, Tone::Accent, selected);
            let id = format!("{}, selected: {selected}", t.id);
            for (name, bg) in [("fill", fill), ("hover", hover)] {
                assert!(contrast(label, bg) >= 4.5, "{id}: label {label:06x} on {name} {bg:06x} is {:.2}:1", contrast(label, bg));
            }
            assert_ne!(inner, fill, "{id}");
            assert!(contrast(inner, fill) >= 3., "{id}: inner ring {inner:06x} on fill {fill:06x} is {:.2}:1", contrast(inner, fill));
            let outer = outer.unwrap_or_else(|| panic!("{id}: an accent button has an outer ring"));
            for (name, page) in [("bg", p.bg), ("surface", p.surface), ("surface-raised", p.surface_raised)] {
                assert!(contrast(outer, page) >= 3., "{id}: outer ring {outer:06x} on {name} {page:06x} is {:.2}:1", contrast(outer, page));
            }
        }
    }
    assert_eq!(Workbench::ext_view_focus_ring_width_for_test(), 2.);
}

/// The Button arm draws an accent button with that look: the doubled ring and the readable label, plain and selected.
#[gpui::test]
fn an_accent_button_is_drawn_with_the_doubled_ring(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "accent-ring", true);
    open(&wb, cx, EDITOR);
    let selected = Node::new(Element::Button { label: "On".into(), icon: None, tone: Tone::Accent, disabled: false, hint: None, selected: true }).key("on");
    render(&wb, cx, EDITOR, &column([button_with("run", "Run", Tone::Accent, false), button("plain", "Plain"), selected]));
    let p = cx.update(|_, cx| *crate::ui::palette(cx));
    let drawn = |path: &str| wb.read_with(cx, |wb, _| wb.ext_view_drawn_button_for_test(path)).unwrap_or_else(|| panic!("{path} drawn"));
    let (fill, label, inner, outer) = drawn("run");
    assert_eq!((fill, label, inner, outer), (p.accent, p.on_accent, p.on_accent, Some(p.focus_ring)));
    let (fill, label, inner, outer) = drawn("on");
    assert_ne!(fill, p.accent, "a selected accent button is drawn pressed");
    assert!(theme::themes::contrast(label, fill) >= 4.5);
    assert_eq!((inner, outer), (p.on_accent, Some(p.focus_ring)));
    let (_, _, inner, outer) = drawn("plain");
    assert_eq!((inner, outer), (p.focus_ring, None), "a plain button keeps the single theme ring");
}

/// The doubled ring is drawn inside the button, so it is whole wherever the button is: first in the view body (which
/// scrolls and clips, with no top padding), flush left in a split pane, and in a list row (which clips to its height).
#[gpui::test]
fn the_accent_ring_lies_inside_every_clipping_container(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "accent-ring-clip", true);
    open(&wb, cx, EDITOR);
    let accent = || button_with("run", "Run", Tone::Accent, false);
    let find = |cx: &mut VisualTestContext, pattern: &str| {
        (0..3).find_map(|tag| cx.debug_bounds(Box::leak(pattern.replace("{tag}", &tag.to_string()).into_boxed_str())))
    };
    let list = Node::new(Element::List { label: "Items".into(), selection: Selection::One }).key("items").child(accent());
    for (tree, button, clip) in [
        (column([accent(), text("below")]), "ext-view-{tag}:button:run", "ext-view-{tag}:body"),
        (Node::new(Element::Split {}).children([text("navigator"), accent()]), "ext-view-{tag}:button:run", "ext-view-{tag}:r:split:content"),
        (column([list]), "ext-view-{tag}:button:items/run", "ext-view-{tag}:r.0:row0"),
    ] {
        render(&wb, cx, EDITOR, &tree);
        let b = find(cx, button).unwrap_or_else(|| panic!("{button} drawn"));
        let c = find(cx, clip).unwrap_or_else(|| panic!("{clip} drawn"));
        assert!(
            b.left() >= c.left() && b.top() >= c.top() && b.right() <= c.right() && b.bottom() <= c.bottom(),
            "the button (and the ring inside it) {b:?} lies within {clip} {c:?}"
        );
        // The two 2 px bands (the outer edge, then the inner band) are between the button's bounds and its fill.
        let fill = find(cx, &button.replace(":button:", ":button-fill:")).expect("the fill is a child inset by the ring");
        let ring = gpui::px(2. * Workbench::ext_view_focus_ring_width_for_test());
        assert_eq!((fill.left() - b.left(), fill.top() - b.top(), b.right() - fill.right(), b.bottom() - fill.bottom()), (ring, ring, ring, ring));
        let path = button.rsplit(':').next().unwrap();
        let (_, _, inner, outer) = wb.read_with(cx, |wb, _| wb.ext_view_drawn_button_for_test(path)).expect("drawn");
        assert!(outer.is_some() && inner != outer.unwrap(), "{path}: a doubled ring");
    }
}

#[test]
fn badge_text_is_at_least_11px() {
    assert!(Workbench::ext_view_badge_text_size_for_test() >= 11.);
}

fn region_select() -> Node {
    Node::new(Element::Select {
        label: "Region".into(),
        options: vec![
            Choice { key: "fra".into(), label: "Frankfurt".into() },
            Choice { key: "iad".into(), label: "Virginia".into() },
            Choice { key: "sfo".into(), label: "San Francisco".into() },
        ],
        selected: Some("fra".into()),
        disabled: false,
        hint: None,
    })
    .key("region")
}

/// A key pressed, then released in a later event, as a person types: what the press did has taken effect.
fn press_apart(cx: &mut VisualTestContext, key: &str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    let k = keystroke.clone();
    cx.update(|window, cx| window.dispatch_event(gpui::PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke: k, is_held: false }), cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx));
    cx.run_until_parked();
}

fn cancels(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).into_iter().filter(|e| e.starts_with(r#"{"cancel""#)).collect()
}

/// Escape that nothing in the view takes is `cancel`, with the path of the control that has the keyboard, a disabled
/// one included (Run while busy is what the user wants to cancel).
#[gpui::test]
fn escape_in_a_view_sends_cancel_with_the_focused_path(cx: &mut TestAppContext) {
    let (wb, cx) = setup_api_1_4(cx, "escape-cancel");
    open(&wb, cx, EDITOR);
    let view = |busy| column([button("first", "First"), button_with("run", "Run", Tone::Accent, busy)]);
    render(&wb, cx, EDITOR, &view(false));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    press(cx, "escape");
    assert_eq!(cancels(&wb, cx), [r#"{"cancel":{"path":["first"]}}"#]);
    cx.simulate_keystrokes("tab");
    render(&wb, cx, EDITOR, &view(true));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("run"));
    press(cx, "escape");
    assert_eq!(cancels(&wb, cx), [r#"{"cancel":{"path":["first"]}}"#, r#"{"cancel":{"path":["run"]}}"#]);
    // Escape with a modifier is not Escape.
    press(cx, "shift-escape");
    assert_eq!(cancels(&wb, cx).len(), 2);
}

/// The control with the keyboard leaves the tree (a pane switch, a table re-keyed by a refresh): the keyboard stays in
/// the view, on its frame, so a `view == '…'` key binding still applies and Escape is still `cancel` (with `[]`).
/// Tab then goes on to the view's controls.
#[gpui::test]
fn the_keyboard_stays_in_the_view_when_its_control_leaves(cx: &mut TestAppContext) {
    let (wb, cx) = setup_api_1_4(cx, "focus-leaves");
    open(&wb, cx, EDITOR);
    let grid = |key: &str| {
        Node::new(Element::Table { label: "Rows".into(), columns: vec!["Id".into()], selection: Selection::One, row_actions: Vec::new() })
            .key(key)
            .child(Node::new(Element::Row { gap: Space(0), pad: Space(0) }).key("r0").child(text("r0")))
    };
    render(&wb, cx, EDITOR, &column([grid("grid-1"), button("next", "Next")]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("grid-1"));
    let binding = gpui::KeyBindingContextPredicate::parse(&crate::ext::gpui_when(&format!("view == '{EDITOR}'")).unwrap()).unwrap();
    let in_view = |cx: &mut VisualTestContext| cx.update(|window, _| binding.depth_of(&window.context_stack()).is_some());
    assert!(in_view(cx));

    render(&wb, cx, EDITOR, &column([grid("grid-2"), button("next", "Next")]));
    assert!(in_view(cx), "a view key binding still applies after the table is re-keyed");
    press(cx, "escape");
    assert_eq!(cancels(&wb, cx), [r#"{"cancel":{"path":[]}}"#], "Escape still reaches the view");
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("grid-2"), "Tab goes on from the frame to the first control");

    // A pane switch: nothing the keyboard was on is left.
    render(&wb, cx, EDITOR, &column([text("Query"), button("run", "Run")]));
    assert!(in_view(cx), "a view key binding still applies after a pane switch");
    press(cx, "escape");
    assert_eq!(cancels(&wb, cx).len(), 2);
}

/// An extension built for an API older than 1.4 (the probe, 1.1) never gets `cancel`: Escape goes on as before.
#[gpui::test]
fn escape_sends_no_cancel_to_an_extension_built_for_an_older_api(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "escape-old-api", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([button("first", "First"), name_input()]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("first"));
    press(cx, "escape");
    assert!(cancels(&wb, cx).is_empty());
    // Nor from a text input, whose Escape the field hands on itself.
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("name"));
    press(cx, "escape");
    assert!(cancels(&wb, cx).is_empty(), "no cancel from a text input either");
}

fn name_input() -> Node {
    Node::new(Element::TextInput { label: "Name".into(), placeholder: String::new(), value: "web".into(), multiline: false, disabled: false, hint: None })
        .key("name")
}

/// The API is read from the extension as it is now, not as it was when the view opened: updated in place to a build for
/// API 1.4, an open view gets `cancel` from then on.
#[gpui::test]
fn an_extension_updated_to_api_1_4_gets_cancel_in_a_view_already_open(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "escape-updated", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([button("first", "First")]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    press(cx, "escape");
    assert!(cancels(&wb, cx).is_empty(), "built for 1.1");

    install(&config_dir_kept("escape-updated"), &MANIFEST.replace("version = \"1.0.0\"", "version = \"1.1.0\""), API_1_4);
    wb.update_in(cx, |wb, window, cx| {
        let _guard = crate::ext_runtime::load_without_exthost_for_test();
        wb.reload_config_for_test(window, cx);
    });
    cx.run_until_parked();
    render(&wb, cx, EDITOR, &column([button("first", "First"), name_input()]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    press(cx, "escape");
    assert_eq!(cancels(&wb, cx), [r#"{"cancel":{"path":["first"]}}"#]);
    cx.simulate_keystrokes("tab");
    press(cx, "escape");
    assert_eq!(cancels(&wb, cx), [r#"{"cancel":{"path":["first"]}}"#, r#"{"cancel":{"path":["name"]}}"#], "a text input sends it too");
}

/// In a text or code input, Escape first closes an open completion list (no `cancel`). With nothing to close it is the
/// view's `cancel` with the field's path, also while the field is disabled (read-only while its query runs).
#[gpui::test]
fn escape_in_a_text_input_closes_its_completions_first_then_cancels(cx: &mut TestAppContext) {
    let (wb, cx) = setup_api_1_4(cx, "escape-field");
    open(&wb, cx, EDITOR);
    let items = [("public.orders", "public.orders"), ("public.order_items", "public.order_items")]
        .map(|(label, insert_text)| ext_ui::CodeSuggestion { label: label.into(), insert_text: insert_text.into() });
    let view = |busy| {
        let sql =
            Node::new(Element::CodeInput { label: "SQL statement".into(), placeholder: String::new(), value: "SELECT public.orer".into(), disabled: busy })
                .key("sql")
                .child(Node::new(Element::CodeSuggestions { items: items.to_vec() }));
        let name = Node::new(Element::TextInput {
            label: "Name".into(),
            placeholder: String::new(),
            value: "web".into(),
            multiline: false,
            disabled: busy,
            hint: None,
        })
        .key("name");
        column([sql, name])
    };
    render(&wb, cx, EDITOR, &view(false));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("sql"));
    cx.simulate_keystrokes("end left left d");
    cx.run_until_parked();
    assert!(cx.debug_bounds("code-completion-item-1").is_some(), "the completion list is open");
    press(cx, "escape");
    assert!(cx.debug_bounds("code-completion-item-1").is_none(), "Escape closed it");
    assert!(cancels(&wb, cx).is_empty(), "closing the list is all that Escape did");
    press(cx, "escape");
    assert_eq!(cancels(&wb, cx), [r#"{"cancel":{"path":["sql"]}}"#], "with nothing to close, Escape cancels");
    // A plain text input, and both fields once disabled while they keep the keyboard.
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("name"));
    press(cx, "escape");
    render(&wb, cx, EDITOR, &view(true));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("name"));
    press(cx, "escape");
    let field = wb.read_with(cx, |wb, _| wb.ext_view_field_for_test(EDITOR, &["name"])).expect("a field");
    assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "web", "Escape does not clear the field");
    assert_eq!(
        cancels(&wb, cx),
        [r#"{"cancel":{"path":["sql"]}}"#, r#"{"cancel":{"path":["name"]}}"#, r#"{"cancel":{"path":["name"]}}"#],
        "one cancel per Escape, never two"
    );
}

/// Space or Enter opens a focused select's menu at the current option; Up and Down move in it, Enter chooses (one
/// `change`) and Escape closes it without a change and without `cancel`. Closed, Up and Down still step the choice.
#[gpui::test]
fn space_or_enter_opens_a_select_and_arrows_choose(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx, "select-keys", true);
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([region_select(), button("go", "Go")]));
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("region"));
    let menu = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, cx| wb.menu_labels(cx));
    let expanded = |cx: &mut VisualTestContext| wb.update_in(cx, |wb, window, _| wb.ext_view_expanded_for_test("Region", window));
    assert_eq!(expanded(cx), Some(false));

    press_apart(cx, "space");
    assert_eq!(menu(cx), Some(vec!["Frankfurt".to_string(), "Virginia".into(), "San Francisco".into()]), "Space opens the menu");
    assert_eq!(expanded(cx), Some(true), "a screen reader hears it open");
    press_apart(cx, "down");
    press_apart(cx, "enter");
    assert_eq!(menu(cx), None, "Enter chooses and closes; its release does not open the menu again");
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("region"), "the keyboard is back on the select");
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()), [r#"{"change":{"path":["region"],"value":{"choice":"iad"}}}"#]);

    press_apart(cx, "enter");
    assert!(menu(cx).is_some(), "Enter opens it too");
    press_apart(cx, "down");
    press_apart(cx, "escape");
    assert_eq!(menu(cx), None);
    assert_eq!(expanded(cx), Some(false));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("region"));
    assert_eq!(wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).len(), 1, "Escape neither changes the choice nor cancels");

    press_apart(cx, "down");
    assert_eq!(
        wb.read_with(cx, |wb, _| wb.ext_view_events_for_test()).last().map(String::as_str),
        Some(r#"{"change":{"path":["region"],"value":{"choice":"sfo"}}}"#)
    );
}

/// `[[keybindings]]` with `when = "view == '…'"` goes through the manifest into the keymap and runs only while the
/// keyboard is in that view: not outside any view, not in another view of the same extension. The key is the one the
/// contributions reference shows, so the example is not refused as a built-in shortcut.
#[gpui::test]
fn a_keybinding_scoped_to_a_view_runs_only_while_that_view_has_focus(cx: &mut TestAppContext) {
    let manifest =
        format!("{MANIFEST}\n[[keybindings]]\nkey = \"secondary-shift-alt-r\"\ncommand = \"core:workbench.toggleZenMode\"\nwhen = \"view == '{EDITOR}'\"\n");
    let (wb, cx) = setup_with(cx, "view-keys", true, &manifest, None);
    let keys = |b: &gpui::KeyBinding| b.keystrokes().iter().map(|k| k.unparse()).collect::<Vec<_>>().join(" ");
    let want = keys(&gpui::KeyBinding::load("secondary-shift-alt-r", Box::new(gpui::NoAction), None, false, None, &gpui::DummyKeyboardMapper).unwrap());
    let bound = cx.update(|_, cx| {
        cx.key_bindings().borrow().bindings().any(|b| keys(b) == want && b.predicate().is_some() && b.action().name().ends_with("ToggleZenMode"))
    });
    assert!(bound, "the extension's binding is in the keymap");
    open(&wb, cx, SIDE);
    render(&wb, cx, SIDE, &column([button("side", "Side")]));
    open(&wb, cx, EDITOR);
    render(&wb, cx, EDITOR, &column([button("board", "Board")]));
    let zen = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.zen_for_test());

    wb.update_in(cx, |wb, window, cx| window.focus(&gpui::Focusable::focus_handle(wb, cx)));
    press(cx, "secondary-shift-alt-r");
    assert!(!zen(cx), "outside any view");
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(SIDE, window, cx));
    assert_eq!(focused(&wb, cx, SIDE).as_deref(), Some("side"));
    press(cx, "secondary-shift-alt-r");
    assert!(!zen(cx), "in another view");
    wb.update_in(cx, |wb, window, cx| wb.focus_ext_view_for_test(EDITOR, window, cx));
    assert_eq!(focused(&wb, cx, EDITOR).as_deref(), Some("board"));
    press(cx, "secondary-shift-alt-r");
    assert!(zen(cx), "in the view it names");
}
