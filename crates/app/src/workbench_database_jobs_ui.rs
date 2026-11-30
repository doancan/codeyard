//! Present scheduled backups and saved transfers in one native picker.

use super::{
    recovery_jobs_ui::{JobHistory, RecoveryCatalog},
    transfer_jobs_list::Row,
    *,
};

#[derive(Clone, Copy)]
pub(super) enum JobList {
    ByType,
    Overview,
}

#[derive(Clone)]
enum Entry {
    Recovery(JobHistory),
    Transfer(Box<Row>),
    Schedule,
    Refresh,
}

impl DatabasePage {
    pub(super) fn open_database_jobs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.transfer_job_list_available(cx) {
            return;
        }
        self.dismiss_postgres_picker(window, cx);
        let (work, _) = self.postgres.start_work(WorkKind::ReadingDatabaseJobs);
        let task = cx.background_spawn(async {
            let profiles = profiles::Store::open_default().and_then(|store| store.load()).unwrap_or_default();
            let transfers = Row::load(&profiles);
            let recovery = RecoveryCatalog::load(profiles);
            (recovery, transfers)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (recovery, transfers) = task.await;
            this.update_in(cx, |page, window, cx| {
                if page.postgres.finish_work(work) && page.transfer_job_list_available(cx) {
                    page.pick_database_jobs(recovery, transfers, window, cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn pick_database_jobs(
        &mut self,
        recovery: std::io::Result<RecoveryCatalog>,
        transfers: std::io::Result<Vec<Row>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        let mut messages = Vec::new();
        match recovery {
            Ok(catalog) => items.extend(catalog.overview_rows().into_iter().map(|(item, job)| (item, Entry::Recovery(job)))),
            Err(_) => messages.push(t("Could not read scheduled backup jobs.")),
        }
        match transfers {
            Ok(rows) => items.extend(rows.into_iter().map(|job| (job.overview_item(), Entry::Transfer(Box::new(job))))),
            Err(_) => messages.push(t("Could not read saved transfer jobs.")),
        }
        if items.is_empty() && messages.is_empty() {
            messages.push(t("No scheduled backups or saved transfers."));
        }
        items.push((pick_item(t("Recovery jobs…"), None), Entry::Schedule));
        items.push((pick_item(t("Refresh database jobs"), None), Entry::Refresh));
        let (items, entries): (Vec<_>, Vec<_>) = items.into_iter().unzip();
        let picker = cx.new(|cx| {
            let picker = Picker::new(vec![Source::List { prefix: "", items }], t("Database jobs"), "", None, cx).with_stacked_details();
            if messages.is_empty() { picker } else { picker.with_message(messages.join("\n")) }
        });
        self.set_postgres_picker(
            picker,
            move |page, _, pick, window, cx| {
                let Pick::Item { source: 0, index } = pick else { return };
                match entries.get(index).cloned() {
                    Some(Entry::Recovery(job)) => page.pick_recovery_job(job, window, cx),
                    Some(Entry::Transfer(job)) => page.pick_transfer_job_details(*job, JobList::Overview, window, cx),
                    Some(Entry::Schedule) => page.open_recovery_jobs(window, cx),
                    Some(Entry::Refresh) => page.open_database_jobs(window, cx),
                    None => {}
                }
            },
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::database_glue::{recovery_jobs_store as backups, transfer_journal as transfers};

    #[test]
    fn job_overview_reads_both_durable_catalogs() {
        let state = tempfile::tempdir().unwrap();
        let test_name = concat!(module_path!(), "::job_overview_fixture").split_once("::").unwrap().1;
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test_name, "--ignored", "--nocapture"])
            .env("CODEYARD_STATE_DIR", state.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    }

    #[gpui::test]
    #[ignore = "initialized by job_overview_reads_both_durable_catalogs"]
    fn job_overview_fixture(cx: &mut gpui::TestAppContext) {
        let state = std::path::PathBuf::from(std::env::var_os("CODEYARD_STATE_DIR").expect("isolated fixture state"));
        let path = state.join("jobs.sqlite");
        let source = rusqlite::Connection::open(&path).unwrap();
        source.execute_batch("CREATE TABLE archived (id INTEGER PRIMARY KEY)").unwrap();
        let store = backups::Store::open_default().unwrap();
        let job = store
            .create(backups::JobSpec { source: backups::Source::SQLite(path), folder: state.clone(), cadence: backups::Cadence::Daily, enabled: true }, 1)
            .unwrap();
        store.queue(&job, 2).unwrap();
        store.claim_due(2).unwrap().unwrap().lease.finish(backups::Outcome::Succeeded, 3).unwrap();
        let spec = transfers::JobSpec {
            scope: "a".repeat(64),
            identity: "b".repeat(64),
            source_layout: "c".repeat(64),
            target_layout: "d".repeat(64),
            groups: vec![transfers::Group { digest: "e".repeat(64), boundary: "f".repeat(64), inserted: 1, updated: 0 }],
            metadata: None,
        };
        transfers::Store::open_default().unwrap().start_job(spec).unwrap();

        let (workbench, cx) = crate::qa_workbench_tests::setup(cx);
        cx.simulate_resize(gpui::size(px(900.), px(780.)));
        workbench.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(OpenDatabaseManager), cx));
        cx.run_until_parked();
        let page = workbench.read_with(cx, |workbench, _| match &workbench.tabs.page {
            Some(Page::Database(page)) => page.clone(),
            _ => panic!("database page did not open"),
        });
        let connections = cx.debug_bounds("postgres-probe").expect("database connections button");
        cx.simulate_click(connections.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        let choose = |cx: &mut gpui::VisualTestContext, query: &str| {
            page.update_in(cx, |page, _, cx| {
                let picker = &page.postgres.picker.as_ref().expect("jobs picker is active").picker;
                picker.update(cx, |picker, cx| picker.set_query(query.into(), cx));
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
        };
        let labels = |cx: &mut gpui::VisualTestContext| page.read_with(cx, |page, cx| page.postgres.picker.as_ref().unwrap().picker.read(cx).labels());
        choose(cx, "Database jobs");
        assert!(labels(cx).iter().any(|label| label.starts_with("Backup ·") && label.contains("jobs.sqlite")));
        assert!(labels(cx).iter().any(|label| label.starts_with("Transfer ·") && label.contains("aaaaaaaaaaaa")));
        choose(cx, "Backup ·");
        assert!(labels(cx).iter().any(|label| label == "Back to database jobs"));
        choose(cx, "Back to database jobs");
        choose(cx, "Transfer ·");
        assert!(labels(cx).iter().any(|label| label == "Back to database jobs"));
        let tree = workbench.update_in(cx, |workbench, window, cx| workbench.a11y_snapshot(window, cx)).to_tree();
        assert!(tree.nodes.iter().any(|(_, node)| node.description().is_some_and(|label| label.contains("0 of 1 groups confirmed"))));
        choose(cx, "Back to database jobs");
        assert!(labels(cx).iter().any(|label| label == "Refresh database jobs"));
    }
}
