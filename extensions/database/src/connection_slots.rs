//! Open database workspaces scoped to the lifetime of the current extension host.

use codeyard_extension::prelude::{Error, Result};

use crate::Workspace;
use crate::driver::Source;

const MAX_CONNECTIONS: usize = 4;

/// The position of a source in the current set of open connections.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Location {
    Active,
    Parked(usize),
}

/// Owns the active workspace and the workspaces available to switch back to.
#[derive(Debug, Default)]
pub(crate) struct ConnectionSlots {
    active: Option<Workspace>,
    parked: Vec<Workspace>,
}

impl ConnectionSlots {
    pub(crate) fn active(&self) -> Option<&Workspace> {
        self.active.as_ref()
    }

    pub(crate) fn active_mut(&mut self) -> Option<&mut Workspace> {
        self.active.as_mut()
    }

    pub(crate) fn parked(&self) -> &[Workspace] {
        &self.parked
    }

    /// Positions are valid until the set of open connections changes.
    pub(crate) fn locate(&self, source: &Source) -> Option<Location> {
        if self.active.as_ref().is_some_and(|workspace| same_connection(&workspace.source, source)) {
            return Some(Location::Active);
        }
        self.parked.iter().position(|workspace| same_connection(&workspace.source, source)).map(Location::Parked)
    }

    /// Reject a new workspace before starting the connection probe when possible.
    pub(crate) fn check_can_open(&self) -> Result<()> {
        self.active.as_ref().map(Workspace::verify_no_changes).transpose()?;
        if self.parked.len() + usize::from(self.active.is_some()) >= MAX_CONNECTIONS {
            return Err(Error::Invalid(format!("Close a connection before opening more than {MAX_CONNECTIONS}.")));
        }
        Ok(())
    }

    /// Install a validated workspace and preserve the previous workspace for switching back.
    pub(crate) fn open(&mut self, workspace: Workspace) -> Result<()> {
        if self.locate(&workspace.source).is_some() {
            return Err(Error::Invalid("This connection is already open. Switch to its workspace.".into()));
        }
        self.check_can_open()?;
        self.set_active(workspace);
        Ok(())
    }

    /// Switch to a workspace whose connection has been validated by the caller.
    pub(crate) fn activate_parked(&mut self, index: usize) -> Result<()> {
        self.active.as_ref().map(Workspace::verify_no_changes).transpose()?;
        if index >= self.parked.len() {
            return Err(Error::Invalid("This workspace is no longer open.".into()));
        }
        let workspace = self.parked.remove(index);
        self.set_active(workspace);
        Ok(())
    }

    /// Close the active connection, leaving the caller to validate a replacement.
    pub(crate) fn close_active(&mut self) -> Result<Option<Workspace>> {
        self.active.as_ref().map(Workspace::verify_no_changes).transpose()?;
        if let Some(workspace) = &mut self.active {
            workspace.completion_catalog.cancel();
        }
        Ok(self.active.take())
    }

    /// Close an inactive workspace without changing the active connection.
    pub(crate) fn close_parked(&mut self, index: usize) -> Result<Option<Workspace>> {
        let Some(workspace) = self.parked.get(index) else { return Ok(None) };
        workspace.verify_no_changes()?;
        Ok(Some(self.parked.remove(index)))
    }

    fn set_active(&mut self, workspace: Workspace) {
        if let Some(mut previous) = self.active.replace(workspace) {
            previous.completion_catalog.cancel();
            self.parked.push(previous);
        }
    }
}

fn same_connection(left: &Source, right: &Source) -> bool {
    match (left, right) {
        (
            Source::File { uri: left_uri, root: left_root, remote: left_remote, host_id: left_host },
            Source::File { uri: right_uri, root: right_root, remote: right_remote, host_id: right_host },
        ) => (left_uri, left_root, left_remote, left_host) == (right_uri, right_root, right_remote, right_host),
        (Source::Server(left), Source::Server(right)) => left.id == right.id,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use codeyard_extension::prelude::json;

    use super::*;
    use crate::driver::{Cell, CellKind, Change, Response};

    fn file(name: &str) -> Source {
        Source::File { uri: format!("file:///project/{name}.db"), root: "file:///project".into(), remote: false, host_id: None }
    }

    fn server(id: u64, host: &str) -> Source {
        Source::Server(
            serde_json::from_value(json!({
                "id": id, "name": "Test", "engine": "postgres", "host": host,
                "port": 5432, "database": "test", "user": "reader", "local_plaintext": false,
            }))
            .unwrap(),
        )
    }

    fn workspace(source: Source, generation: u64) -> Workspace {
        Workspace::new(source, Response::default(), generation)
    }

    #[test]
    fn switching_restores_each_workspaces_draft_and_history() {
        let first = file("first");
        let second = file("second");
        let mut slots = ConnectionSlots::default();
        slots.open(workspace(first.clone(), 1)).unwrap();
        let active = slots.active_mut().unwrap();
        active.queries.active_mut().draft = "SELECT 1".into();
        active.history.push("SELECT 'old'".into());
        slots.open(workspace(second.clone(), 2)).unwrap();
        let active = slots.active_mut().unwrap();
        assert_eq!(active.queries.active().id, 1);
        assert!(active.queries.active().draft.is_empty());
        active.queries.active_mut().draft = "SELECT 2".into();

        assert_eq!(slots.locate(&first), Some(Location::Parked(0)));
        slots.activate_parked(0).unwrap();
        assert_eq!(slots.locate(&first), Some(Location::Active));
        assert_eq!(slots.locate(&second), Some(Location::Parked(0)));
        let active = slots.active().unwrap();
        assert_eq!(active.generation, 1, "the caller owns activation generation");
        assert_eq!(active.queries.active().draft, "SELECT 1");
        assert_eq!(active.history, ["SELECT 'old'"]);
        assert_eq!(slots.parked()[0].queries.active().draft, "SELECT 2");
    }

    #[test]
    fn duplicate_detection_uses_profile_identity_and_file_scope() {
        let mut slots = ConnectionSlots::default();
        let original = server(5, "one.example");
        slots.open(workspace(original, 1)).unwrap();
        let changed = server(5, "two.example");
        assert_eq!(slots.locate(&changed), Some(Location::Active));
        assert!(slots.open(workspace(changed, 2)).is_err());
        assert_eq!(slots.locate(&server(7, "one.example")), None);

        let original = file("sample");
        slots.open(workspace(original.clone(), 2)).unwrap();
        assert_eq!(slots.locate(&original), Some(Location::Active));
        let other_scope = Source::File { uri: "file:///project/sample.db".into(), root: "file:///".into(), remote: false, host_id: None };
        assert_eq!(slots.locate(&other_scope), None);
        let remote = Source::File { uri: "file:///project/sample.db".into(), root: "file:///project".into(), remote: true, host_id: Some("a".repeat(64)) };
        assert_eq!(slots.locate(&remote), None);
    }

    #[test]
    fn reaches_the_limit_without_eviction_and_reclaims_a_closed_slot() {
        let mut slots = ConnectionSlots::default();
        for index in 0..MAX_CONNECTIONS {
            slots.open(workspace(file(&index.to_string()), index as u64)).unwrap();
        }
        let extra = file("extra");
        assert!(slots.check_can_open().is_err());
        assert!(slots.open(workspace(extra.clone(), 10)).is_err());
        for index in 0..MAX_CONNECTIONS {
            assert!(slots.locate(&file(&index.to_string())).is_some());
        }
        assert!(slots.close_parked(0).unwrap().is_some());
        assert_eq!(slots.locate(&file("0")), None);
        slots.open(workspace(extra.clone(), 10)).unwrap();
        assert_eq!(slots.locate(&extra), Some(Location::Active));
        assert!(slots.close_active().unwrap().is_some());
        assert!(slots.active().is_none());
        assert_eq!(slots.parked().len(), MAX_CONNECTIONS - 1);
        slots.activate_parked(0).unwrap();
        assert!(slots.active().is_some());
    }

    #[test]
    fn pending_changes_block_switch_or_close_without_changing_slots() {
        let first = file("first");
        let second = file("second");
        let mut slots = ConnectionSlots::default();
        slots.open(workspace(first.clone(), 1)).unwrap();
        slots.open(workspace(second.clone(), 2)).unwrap();
        slots.active_mut().unwrap().changes.push(Change::Update {
            column: "label".into(),
            original: Default::default(),
            replacement: Cell { kind: CellKind::Text, text: "New label".into() },
        });
        assert!(slots.check_can_open().is_err());
        assert!(slots.activate_parked(0).is_err());
        assert!(slots.close_active().is_err());
        assert_eq!(slots.locate(&first), Some(Location::Parked(0)));
        assert_eq!(slots.locate(&second), Some(Location::Active));
        assert_eq!(slots.active().unwrap().changes.len(), 1);
    }
}
