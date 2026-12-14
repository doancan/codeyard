use super::*;
use crate::i18n::{t, tf};

fn r(host: Option<&str>, path: &str, at: i64) -> RecentWorkspace {
    RecentWorkspace { host: host.map(str::to_string), path: path.to_string(), last_opened_at: at }
}

fn key(host: Option<&str>, path: &str) -> ProjectKey {
    (host.map(str::to_string), path.to_string())
}

fn offer<'a>(recent: &'a [RecentWorkspace], pinned: &'a [ProjectKey], open: &'a [ProjectKey], live: &'a [String]) -> Offer<'a> {
    Offer { recent, pinned, open, live, docker_enabled: true }
}

fn folders(lines: &[RecentLine]) -> Vec<(Option<String>, String)> {
    lines
        .iter()
        .filter_map(|line| match line {
            RecentLine::Folder(r) => Some((r.host.clone(), r.path.clone())),
            RecentLine::Heading { .. } => None,
        })
        .collect()
}

fn headings(lines: &[RecentLine]) -> Vec<(Option<String>, bool)> {
    lines
        .iter()
        .filter_map(|line| match line {
            RecentLine::Heading { host, connected } => Some((host.clone(), *connected)),
            RecentLine::Folder(_) => None,
        })
        .collect()
}

/// This computer first, then each SSH host in the order of its most recent folder; inside a group the pinned folders come
/// first (in pin order), then the rest by last opened.
#[test]
fn groups_this_computer_first_then_hosts_by_their_newest_folder() {
    let recent = [
        r(Some("box"), "/srv/api", 90),
        r(None, "/Users/me/notes", 80),
        r(Some("mess-d"), "/mess-apps/erp", 70),
        r(None, "/Users/me/Projects/site", 60),
        r(Some("mess-d"), "/srv/apps/billing", 50),
        r(None, "/Users/me/Projects/clients/acme/api", 40),
    ];
    let pinned = [key(None, "/Users/me/Projects/clients/acme/api")];
    let live = ["mess-d".to_string()];
    let lines = recent_menu(&offer(&recent, &pinned, &[], &live));
    assert_eq!(headings(&lines), [(None, true), (Some("box".into()), false), (Some("mess-d".into()), true)]);
    assert_eq!(
        folders(&lines),
        [
            key(None, "/Users/me/Projects/clients/acme/api"),
            key(None, "/Users/me/notes"),
            key(None, "/Users/me/Projects/site"),
            key(Some("box"), "/srv/api"),
            key(Some("mess-d"), "/mess-apps/erp"),
            key(Some("mess-d"), "/srv/apps/billing"),
        ]
    );
    assert!(matches!(lines[0], RecentLine::Heading { host: None, .. }), "a heading opens every group");
}

/// A folder open in any window (this one included) is not offered; a host with nothing left has no heading.
#[test]
fn folders_open_anywhere_are_left_out_and_empty_groups_have_no_heading() {
    let recent = [r(None, "/a", 3), r(Some("box"), "/b", 2), r(None, "/c", 1)];
    let open = [key(Some("box"), "/b"), key(None, "/c")];
    let lines = recent_menu(&offer(&recent, &[], &open, &[]));
    assert_eq!(folders(&lines), [key(None, "/a")]);
    assert_eq!(headings(&lines), [(None, true)]);
    let all_open = [key(None, "/a"), key(Some("box"), "/b"), key(None, "/c")];
    assert!(recent_menu(&offer(&recent, &[], &all_open, &[])).is_empty(), "nothing left to offer");
}

/// Docker targets are offered only while Docker is on (the switcher's rule).
#[test]
fn docker_targets_follow_the_docker_setting() {
    let recent = [r(Some("docker:web"), "/app", 2), r(None, "/a", 1)];
    let on = recent_menu(&offer(&recent, &[], &[], &[]));
    assert!(folders(&on).contains(&key(Some("docker:web"), "/app")));
    let off = recent_menu(&Offer { docker_enabled: false, ..offer(&recent, &[], &[], &[]) });
    assert_eq!(folders(&off), [key(None, "/a")]);
}

/// At most twelve folders: the pinned ones and then the newest, wherever they are; headings do not count.
#[test]
fn at_most_twelve_folders_the_pinned_and_the_newest() {
    let mut recent: Vec<RecentWorkspace> = (0..20).map(|i| r(None, &format!("/local/{i}"), 1000 - i)).collect();
    recent.push(r(Some("box"), "/old", 1));
    let pinned = [key(Some("box"), "/old")];
    let lines = recent_menu(&offer(&recent, &pinned, &[], &[]));
    let shown = folders(&lines);
    assert_eq!(shown.len(), MAX_RECENT_ROWS);
    assert!(shown.contains(&key(Some("box"), "/old")), "a pinned folder is always offered");
    assert!(shown.contains(&key(None, "/local/0")) && !shown.contains(&key(None, "/local/11")), "then the newest: {shown:?}");
}

/// The menu rows: a heading per group (not selectable), the folder's name with its parent dimmed on the right (home as ~), and
/// *All Recent Projects…* last with its key; each folder row picks its own entry of the snapshot.
#[test]
fn entries_name_the_folder_and_show_its_parent() {
    let recent = [r(None, "/home/me/Documents/notes", 3), r(Some("box"), "/srv/api", 2)];
    let lines = recent_menu(&offer(&recent, &[], &[], &[]));
    let local = |p: &str| p.replacen("/home/me", "~", 1);
    let (entries, picks) = recent_entries(&lines, &local, Some("⌃R".into()));
    let labels: Vec<String> = entries.iter().map(|(item, _)| item.label.to_string()).collect();
    assert_eq!(labels, [t("This computer").to_string(), "notes".into(), tf("{} (not connected)", &[&"box"]), "api".into(), t("All Recent Projects…").into()]);
    assert!(entries[0].0.heading && !entries[0].0.enabled, "a heading is not selectable");
    assert_eq!(entries[1].0.detail.as_ref().map(|s| s.as_ref()), Some("~/Documents"));
    assert_eq!(entries[3].0.detail.as_ref().map(|s| s.as_ref()), Some("/srv"));
    assert_eq!(entries[1].1, RailCmd::OpenRecent(0));
    assert_eq!(entries[3].1, RailCmd::OpenRecent(1));
    assert_eq!(picks, [recent[0].clone(), recent[1].clone()]);
    let all = entries.last().unwrap();
    assert_eq!((all.0.shortcut.as_ref().map(|s| s.as_ref()), all.1, all.0.separator), (Some("⌃R"), RailCmd::AllRecent, true));
    assert!(entries[2].0.separator && !entries[0].0.separator, "a line between groups");
    // A host's folder under the same path as this computer's home is not shortened with this computer's ~.
    let remote = [r(Some("box"), "/home/me/web/site", 1)];
    let (on_host, _) = recent_entries(&recent_menu(&offer(&remote, &[], &[], &[])), &local, None);
    assert_eq!(on_host[1].0.detail.as_ref().map(|s| s.as_ref()), Some("/home/me/web"));
    assert_eq!(
        entries[1].0.description.as_ref().map(|s| s.as_ref()),
        Some(&*format!("~/Documents/notes · {}", t("This computer"))),
        "what a screen reader says"
    );
}

/// A folder at the root shows "/" as its parent; a very long parent keeps its start and end around an ellipsis; non-ASCII
/// names are cut on character boundaries.
#[test]
fn parents_are_short_and_cut_on_characters() {
    assert_eq!(parent_shown("/mess", &|p: &str| p.to_string()), "/");
    let long = format!("/srv/{}/çalışma/şube/proje", "çok-uzun-bir-klasör-adı/".repeat(4));
    let shown = parent_shown(&long, &|p: &str| p.to_string());
    assert!(shown.chars().count() <= MAX_PARENT_CHARS, "{shown}");
    assert!(shown.starts_with("/srv/") && shown.ends_with("/şube") && shown.contains('…'), "{shown}");
}

/// The picker's *Recent on <host>*: that host's folders, newest first and the open ones after them (marked), at most five.
#[test]
fn host_recents_are_that_hosts_newest_with_open_ones_marked() {
    let recent = [
        r(Some("mess-d"), "/mess", 100),
        r(Some("mess-d"), "/mess-apps/erp", 90),
        r(Some("box"), "/srv/api", 85),
        r(None, "/local", 80),
        r(Some("mess-d"), "/srv/apps/billing", 70),
    ];
    let open = [key(Some("mess-d"), "/mess")];
    let got = host_recents(&recent, &open, "mess-d", MAX_HOST_RECENTS);
    let paths: Vec<(&str, bool)> = got.iter().map(|(r, open)| (r.path.as_str(), *open)).collect();
    assert_eq!(paths, [("/mess-apps/erp", false), ("/srv/apps/billing", false), ("/mess", true)]);
    let many: Vec<RecentWorkspace> = (0..9).map(|i| r(Some("h"), &format!("/{i}"), 100 - i)).collect();
    assert_eq!(host_recents(&many, &[], "h", MAX_HOST_RECENTS).len(), MAX_HOST_RECENTS);
}
