//! Reports in `testdata/coverage` (see its README): two made by the tools themselves, one written by hand for paths made
//! on another machine.

use super::*;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/testdata/coverage/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// (covered, uncovered) 1-based line numbers of a file, as the gutter shows them.
fn marks(file: &FileCoverage, last_line: usize) -> (Vec<usize>, Vec<usize>) {
    let mut covered = Vec::new();
    let mut uncovered = Vec::new();
    for line in 0..last_line {
        match file.line(line) {
            Some(LineCoverage::Covered) => covered.push(line + 1),
            Some(LineCoverage::Uncovered) => uncovered.push(line + 1),
            None => {}
        }
    }
    (covered, uncovered)
}

fn keys(coverage: &Coverage) -> Vec<&str> {
    coverage.keys().map(String::as_str).collect()
}

#[test]
fn lcov_from_node_with_a_relative_unicode_path() {
    let coverage = parse(&fixture("lcov-node.info"), "/work/demo", None);
    assert_eq!(keys(&coverage), ["src/şehir.js"]);
    let file = &coverage["src/şehir.js"];
    assert_eq!(marks(file, 20), (vec![1, 2, 5, 6, 7], vec![3, 4]));
    assert_eq!(file.counts(), (5, 7));
    assert_eq!(file.percent(), Some(71), "rounded down: 71.4");
}

#[test]
fn lcov_absolute_paths_crlf_and_windows_separators() {
    for root in ["/work/proj", "/work/proj/"] {
        let coverage = parse(&fixture("lcov-absolute-crlf.info"), root, None);
        // `/elsewhere/dep.rs` is outside the folder: it has no file here to mark.
        assert_eq!(keys(&coverage), ["src/main.rs", "src/win.rs"], "root {root}");
        assert_eq!(marks(&coverage["src/main.rs"], 10), (vec![2], vec![3]));
        assert_eq!(marks(&coverage["src/win.rs"], 10), (vec![7], vec![]));
    }
}

#[test]
fn go_profile_maps_import_paths_through_the_module() {
    let go_mod = fixture("go-mod.txt");
    let module = go_module(&go_mod);
    assert_eq!(module, Some("example.com/shop"));
    let coverage = parse(&fixture("go-shop.out"), "/work/shop", module);
    assert_eq!(keys(&coverage), ["cart/cart.go", "price/price.go"]);
    // A block ending in column 1 stops before that line (`7.3,8.1` is lines 7 only): the closing brace is not marked.
    assert_eq!(marks(&coverage["cart/cart.go"], 30), (vec![5, 6, 7, 9], vec![14, 15, 17]));
    assert_eq!(marks(&coverage["price/price.go"], 30), (vec![5, 8], vec![6]));
    assert_eq!(coverage["cart/cart.go"].percent(), Some(57));
    assert_eq!(coverage["price/price.go"].percent(), Some(66));
}

#[test]
fn go_merged_profiles_repeat_the_mode_and_any_hit_wins() {
    let text = "mode: set\nexample.com/shop/a.go:3.2,5.10 2 0\nexample.com/shop/a.go:5.10,6.3 1 0\n\
                mode: set\nexample.com/shop/a.go:3.2,5.10 2 1\nexample.com/other/b.go:1.1,2.2 1 1\n";
    let coverage = parse(text, "/r", Some("example.com/shop"));
    // A module outside this one has no file in the folder.
    assert_eq!(keys(&coverage), ["a.go"]);
    assert_eq!(marks(&coverage["a.go"], 10), (vec![3, 4, 5], vec![6]));
}

#[test]
fn go_without_a_module_keeps_relative_paths_and_maps_absolute_ones() {
    let text = "mode: count\ncmd/main.go:2.1,3.2 1 4\n/r/pkg/x.go:1.1,1.9 1 0\n_/r/old/y.go:4.1,4.5 1 1\n";
    let coverage = parse(text, "/r", None);
    assert_eq!(keys(&coverage), ["cmd/main.go", "old/y.go", "pkg/x.go"]);
    assert_eq!(marks(&coverage["pkg/x.go"], 5), (vec![], vec![1]));
}

#[test]
fn go_module_line_forms() {
    assert_eq!(go_module("module example.com/a\n"), Some("example.com/a"));
    assert_eq!(go_module("// c\nmodule \"example.com/q\" // x\r\n"), Some("example.com/q"));
    assert_eq!(go_module("go 1.22\n"), None);
    assert_eq!(go_module(""), None);
}

#[test]
fn duplicate_lcov_records_of_one_file_merge() {
    let text = "SF:a.rs\nDA:1,0\nDA:2,0\nend_of_record\nSF:a.rs\nDA:2,5\nDA:3,0\nend_of_record\n";
    let coverage = parse(text, "/r", None);
    assert_eq!(marks(&coverage["a.rs"], 5), (vec![2], vec![1, 3]));
}

#[test]
fn bad_and_empty_input_gives_no_marks() {
    assert!(parse("", "/r", None).is_empty());
    assert!(parse("\n\r\n", "/r", None).is_empty());
    assert!(parse("mode: set\n", "/r", None).is_empty());
    // Line 0, a huge line number, counts that are not numbers and records with no file are skipped, not guessed.
    let text = "DA:1,1\nSF:a.rs\nDA:0,1\nDA:x,1\nDA:2,-\nDA:99999999999,1\nDA:4,1,checksum\nend_of_record\nSF:\nDA:1,1\n";
    let coverage = parse(text, "/r", None);
    assert_eq!(keys(&coverage), ["a.rs"]);
    assert_eq!(marks(&coverage["a.rs"], 10), (vec![4], vec![]));
    let go = parse("mode: set\na.go:x,1.1 1 1\na.go:3.1 1 1\na.go:2.1,1.1 1 1\na.go:1.1,1.2 one 1\n", "/r", None);
    assert!(go.is_empty(), "{go:?}");
}

#[test]
fn paths_are_normalised_against_the_folder() {
    assert_eq!(relative_to("/r", "./a/../b.rs").as_deref(), Some("b.rs"));
    assert_eq!(relative_to("/r", "a//b/./c.rs").as_deref(), Some("a/b/c.rs"));
    assert_eq!(relative_to("/r", "../x.rs"), None);
    assert_eq!(relative_to("/r", "/r"), None);
    assert_eq!(relative_to("/r", "/rx/a.rs"), None, "a sibling folder with the same prefix");
    assert_eq!(relative_to("/r/", "/r/a.rs").as_deref(), Some("a.rs"));
    assert_eq!(relative_to("C:/w", "C:\\w\\src\\a.rs").as_deref(), Some("src/a.rs"));
    assert_eq!(relative_to("C:/w", "c:/w/src/a.rs").as_deref(), Some("src/a.rs"), "drive letters ignore case");
    assert_eq!(relative_to("c:/proj", "C:\\proj\\src\\a.rs").as_deref(), Some("src/a.rs"));
    assert_eq!(relative_to("C:/Çalışma", "c:/çalışma/a.rs").as_deref(), Some("a.rs"), "so does the rest of a Windows path");
    assert_eq!(relative_to("C:/w", "C:/wx/a.rs"), None);
    assert_eq!(relative_to("/R", "/r/a.rs"), None, "Unix paths are case-sensitive");
    assert_eq!(relative_to("/", "/etc/a.conf").as_deref(), Some("etc/a.conf"));
    assert_eq!(relative_to("/r", ""), None);
}

#[test]
fn a_file_with_no_instrumented_line_has_no_percentage() {
    let file = FileCoverage::default();
    assert_eq!((file.percent(), file.line(0), file.counts()), (None, None, (0, 0)));
    let mut all = Coverage::new();
    assert_eq!(total(all.values()), None);
    all.insert("a".into(), parse("SF:a\nDA:1,1\nDA:2,0\n", "/r", None).remove("a").unwrap());
    all.insert("b".into(), parse("SF:b\nDA:1,1\nDA:2,1\n", "/r", None).remove("b").unwrap());
    assert_eq!(total(all.values()), Some(75));
    assert_eq!(all["b"].percent(), Some(100));
}

#[test]
fn a_report_older_than_the_file_is_stale() {
    assert!(is_stale(1_000, 1_001));
    assert!(!is_stale(1_000, 1_000));
    assert!(!is_stale(1_000, 999));
}

#[test]
fn many_lines_stay_small() {
    let mut text = String::from("SF:big.rs\n");
    for line in 1..=200_000 {
        text.push_str(&format!("DA:{line},{}\n", line % 2));
    }
    let coverage = parse(&text, "/r", None);
    let file = &coverage["big.rs"];
    assert_eq!(file.counts(), (100_000, 200_000));
    assert_eq!(file.line(199_999), Some(LineCoverage::Uncovered));
    assert_eq!(file.line(199_998), Some(LineCoverage::Covered));
    assert!(file.heap_bytes() <= 2 * 200_000 / 8 + 64, "two bits per line: {}", file.heap_bytes());
}

#[test]
fn a_hostile_report_cannot_take_much_memory_or_time() {
    // Thousands of files each claiming a line near the limit: the lines past the budget are ignored.
    let lcov: String = (0..5_000).map(|i| format!("SF:f{i}\nDA:3999999,1\nend_of_record\n")).collect();
    let started = std::time::Instant::now();
    let parsed = parse(&lcov, "/r", None);
    let bytes: usize = parsed.values().map(FileCoverage::heap_bytes).sum();
    assert!(bytes <= (MAX_WORDS + 2) * 8, "{bytes} bytes");
    // Go blocks spanning millions of lines are filled a word at a time.
    let go: String = std::iter::once("mode: set\n".to_string()).chain((0..20_000).map(|_| "a.go:1.1,3000000.2 1 1\n".to_string())).collect();
    let file = parse(&go, "/r", None).remove("a.go").unwrap();
    assert_eq!(file.counts(), (3_000_000, 3_000_000));
    assert_eq!(file.line(2_999_999), Some(LineCoverage::Covered));
    assert_eq!(file.line(3_000_000), None);
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
}

#[test]
fn a_block_inside_one_word_marks_only_its_lines() {
    let file = parse("mode: set\na.go:70.1,75.2 1 1\na.go:126.1,130.2 1 0\n", "/r", None).remove("a.go").unwrap();
    assert_eq!(marks(&file, 140), ((70..=75).collect(), (126..=130).collect()));
}

#[test]
fn patterns_split_into_a_folder_to_read_and_a_glob() {
    assert_eq!(Pattern::parse("lcov.info"), Some(Pattern::File("lcov.info".into())));
    assert_eq!(Pattern::parse("./coverage/lcov.info"), Some(Pattern::File("coverage/lcov.info".into())));
    assert_eq!(Pattern::parse("coverage/**/lcov.info"), Some(Pattern::Glob { base: "coverage".into(), glob: "coverage/**/lcov.info".into() }));
    assert_eq!(Pattern::parse("*.lcov"), Some(Pattern::Glob { base: String::new(), glob: "*.lcov".into() }));
    // Reports are read in the folder only.
    for outside in ["", "  ", "/etc/lcov.info", "../lcov.info", "a/../../x", "C:\\x\\lcov.info"] {
        assert_eq!(Pattern::parse(outside), None, "{outside:?}");
    }
    assert!(Pattern::parse("coverage/**/lcov.info").unwrap().matches("coverage/unit/lcov.info"));
    assert!(!Pattern::parse("coverage/**/lcov.info").unwrap().matches("other/lcov.info"));
    assert!(Pattern::parse("lcov.info").unwrap().matches("lcov.info"));
}

/// The gutter marks are told apart by shape as well as colour; both colours must still stand out from the gutter (3:1 for
/// graphics) on the plain background and on the current line, in every built-in theme.
#[test]
fn mark_colours_stand_out_in_every_theme() {
    let mut worst = f64::MAX;
    for t in theme::themes::builtin() {
        let p = t.palette;
        for mark in [LineCoverage::Covered, LineCoverage::Uncovered] {
            for (name, bg) in [("bg", p.bg), ("current-line", p.current_line)] {
                let ratio = theme::themes::contrast(mark_color(&p, mark), bg);
                worst = worst.min(ratio);
                assert!(ratio >= 3.0, "{}: {mark:?} on {name} is {ratio:.2}:1", t.id);
            }
        }
        assert_ne!(mark_color(&p, LineCoverage::Covered), mark_color(&p, LineCoverage::Uncovered), "{}", t.id);
    }
    assert!(worst >= 3.0, "{worst}");
}
