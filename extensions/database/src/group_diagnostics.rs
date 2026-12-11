//! A connection group report with only the metadata needed to compare health.

use crate::driver::{Cell, CellKind, Grid, Profile};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    Pending,
    Testing,
    Passed,
    Failed,
    Unavailable,
    Cancelled,
    NotTested,
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Self::Pending => "Waiting",
            Self::Testing => "Testing",
            Self::Passed => "Passed",
            Self::Failed => "Failed",
            Self::Unavailable => "Unavailable",
            Self::Cancelled => "Cancelled",
            Self::NotTested => "Not tested",
        }
    }
}

pub(crate) fn grid(profiles: &[Profile]) -> Grid {
    let columns = ["Connection", "Environment", "Engine", "Result", "Transport", "Connect and ping"].map(str::to_owned).into();
    let rows = profiles
        .iter()
        .map(|profile| {
            vec![
                text(crate::view::label(&profile.name)),
                text(profile.environment.label()),
                text(profile.engine.label()),
                text(Outcome::Pending.label()),
                text(""),
                text(""),
            ]
        })
        .collect();
    Grid { columns, rows, more_rows: false, hidden_columns: 0 }
}

pub(crate) fn set_outcome(grid: &mut Grid, index: usize, outcome: Outcome, diagnostic: Option<&Grid>) {
    let Some([_, _, _, result, transport, latency]) = grid.rows.get_mut(index).map(Vec::as_mut_slice) else { return };
    let details = diagnostic.filter(|_| outcome == Outcome::Passed).and_then(summary);
    let outcome = if outcome == Outcome::Passed && details.is_none() { Outcome::Failed } else { outcome };
    *result = text(outcome.label());
    *transport = text(details.map_or("", |details| details.transport));
    *latency = text(details.map_or_else(String::new, |details| format!("{} ms", details.elapsed_ms)));
}

pub(crate) fn passed(diagnostic: &Grid) -> bool {
    summary(diagnostic).is_some()
}

#[derive(Clone, Copy)]
struct Summary {
    transport: &'static str,
    elapsed_ms: u64,
}

fn summary(diagnostic: &Grid) -> Option<Summary> {
    if diagnostic.columns != ["Check", "Result"] || diagnostic.more_rows || diagnostic.hidden_columns != 0 {
        return None;
    }
    let mut transport = None;
    let mut read_only = false;
    let mut elapsed_ms = None;
    for row in &diagnostic.rows {
        let [key, value] = row.as_slice() else { return None };
        if key.kind != CellKind::Text {
            return None;
        }
        let result = value.text.as_str();
        match key.text.as_str() {
            "Transport" if value.kind == CellKind::Text && transport.is_none() => {
                transport = Some(match result {
                    "TLS (verified)" => "TLS (verified)",
                    "Plaintext (numeric loopback)" => "Plaintext (numeric loopback)",
                    _ => return None,
                });
            }
            "Read-only transaction" if value.kind == CellKind::Text && !read_only && matches!(result, "Verified" | "Accepted by server") => {
                read_only = true;
            }
            "Connect and ping" if value.kind == CellKind::Text && elapsed_ms.is_none() => {
                let integer = result.strip_suffix(" ms")?;
                if !integer.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                elapsed_ms = Some(integer.parse().ok()?);
            }
            "Transport" | "Read-only transaction" | "Connect and ping" => return None,
            _ => {}
        }
    }
    if !read_only {
        return None;
    }
    Some(Summary { transport: transport?, elapsed_ms: elapsed_ms? })
}

fn text(value: impl Into<String>) -> Cell {
    Cell { kind: CellKind::Text, text: value.into() }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn diagnostic(transport: &str, read_only: &str, latency: &str) -> Grid {
        Grid {
            columns: vec!["Check".into(), "Result".into()],
            rows: vec![
                vec![text("User"), text("sensitive account name")],
                vec![text("Transport"), text(transport)],
                vec![text("Read-only transaction"), text(read_only)],
                vec![text("Connect and ping"), text(latency)],
            ],
            more_rows: false,
            hidden_columns: 0,
        }
    }

    #[test]
    fn summarizes_only_valid_success_and_removes_metadata_after_a_nonpass() {
        let profile = serde_json::from_value(json!({
            "id":3,"name":"Daily reporting","engine":"mysql","host":"internal.example","port":3306,
            "database":"private db","user":"private user","local_plaintext":false,"ca_certificate_pem":"private cert","environment":"staging"
        }))
        .unwrap();
        let mut grid = grid(&[profile]);
        assert_eq!(grid.columns, ["Connection", "Environment", "Engine", "Result", "Transport", "Connect and ping"]);
        assert_eq!(grid.rows[0], [text("Daily reporting"), text("Staging"), text("MySQL"), text("Waiting"), text(""), text("")]);
        let good = diagnostic("TLS (verified)", "Accepted by server", "37 ms");
        assert!(passed(&good));
        set_outcome(&mut grid, 0, Outcome::Passed, Some(&good));
        assert_eq!(&grid.rows[0][3..], &[text("Passed"), text("TLS (verified)"), text("37 ms")]);

        let local = diagnostic("Plaintext (numeric loopback)", "Verified", "0 ms");
        assert!(passed(&local));
        set_outcome(&mut grid, 0, Outcome::Passed, Some(&local));
        assert_eq!(&grid.rows[0][3..], &[text("Passed"), text("Plaintext (numeric loopback)"), text("0 ms")]);
        for (outcome, label) in [
            (Outcome::Testing, "Testing"),
            (Outcome::Failed, "Failed"),
            (Outcome::Unavailable, "Unavailable"),
            (Outcome::Cancelled, "Cancelled"),
            (Outcome::NotTested, "Not tested"),
        ] {
            set_outcome(&mut grid, 0, outcome, Some(&good));
            assert_eq!(&grid.rows[0][3..], &[text(label), text(""), text("")]);
        }
        assert!(!format!("{grid:?}").contains("private"));
    }

    #[test]
    fn rejects_missing_duplicate_clipped_and_unrecognized_checks() {
        let fresh = || diagnostic("TLS (verified)", "Verified", "15 ms");
        let mut duplicate = fresh();
        duplicate.rows.push(duplicate.rows[1].clone());
        let mut missing = fresh();
        missing.rows.pop();
        let mut clipped = fresh();
        clipped.rows[3][1].kind = CellKind::Truncated;
        let mut malformed = fresh();
        malformed.rows[1].push(text("extra"));
        let mut capped = fresh();
        capped.more_rows = true;
        let mut report = Grid { columns: Vec::new(), rows: vec![vec![text(""); 6]], hidden_columns: 0, more_rows: false };
        for invalid in [
            duplicate,
            missing,
            clipped,
            malformed,
            capped,
            diagnostic("TLS (unknown)", "Verified", "1 ms"),
            diagnostic("TLS (verified)", "Passed", "1 ms"),
            diagnostic("TLS (verified)", "Verified", "+1 ms"),
            diagnostic("TLS (verified)", "Verified", "18446744073709551616 ms"),
        ] {
            assert!(!passed(&invalid));
            set_outcome(&mut report, 0, Outcome::Passed, Some(&invalid));
            assert_eq!(&report.rows[0][3..], &[text("Failed"), text(""), text("")]);
        }
    }
}
