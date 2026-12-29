//! Reading the two texts of a changed file for the page. Every side is measured before it is read (`git cat-file
//! --batch-check` for the index and HEAD, a stat for the working file), so a file over the cap is never fetched: over
//! SSH its bytes would cross the connection only to be thrown away. A working file that is there but cannot be read
//! says why instead of passing for a deletion.

use host::{Host, HostError};
use proto::{Error, Kind};

use super::list::Skip;
use crate::diff::guard::MAX_BYTES;
use crate::git;
use crate::i18n::t;

type Texts = (Option<String>, Option<String>);

fn over_cap(size: Option<u64>) -> bool {
    size.is_some_and(|bytes| bytes > MAX_BYTES as u64)
}

/// The sizes of the git objects, for the ones git could tell (a git that fails leaves the reading to fail on its own).
fn object_sizes(host: &dyn Host, root: &str, specs: &[&str]) -> Vec<Option<u64>> {
    git::blob_sizes(host, root, specs).unwrap_or_else(|_| vec![None; specs.len()])
}

/// The working file's text with the way a read can end: `Ok(None)` when it is not there (or is not a file: a submodule's
/// folder), `Err` when it is too big or could not be read.
fn working_text(host: &dyn Host, root: &str, rel: &str) -> Result<Option<String>, Skip> {
    let path = format!("{}/{rel}", root.trim_end_matches('/'));
    let meta = match host.stat(&path) {
        Ok(meta) => meta,
        Err(HostError::Op(Error::NotFound(_))) => return Ok(None),
        Err(e) => return Err(unreadable(&e)),
    };
    if meta.kind != Kind::File {
        return Ok(None);
    }
    if over_cap(Some(meta.size)) {
        return Err(Skip::TooLarge);
    }
    match host.read(&path) {
        Ok((bytes, _)) => Ok(Some(crate::diff_stage::normalize(&String::from_utf8_lossy(&bytes)))),
        Err(HostError::Op(Error::NotFound(_))) => Ok(None),
        Err(HostError::Op(Error::TooLarge { .. })) => Err(Skip::TooLarge),
        Err(e) => Err(unreadable(&e)),
    }
}

fn unreadable(error: &HostError) -> Skip {
    Skip::Unreadable(match error {
        HostError::Op(Error::PermissionDenied(_)) => t("permission denied").to_string(),
        other => other.to_string(),
    })
}

/// A file's two texts as the page shows them (`HEAD` and the index, or the index and the working file; `orig` is the path
/// in `HEAD`), or why it shows its header only.
pub(crate) fn read_texts(host: &dyn Host, root: &str, rel: &str, orig: &str, staged: bool) -> Result<Texts, Skip> {
    let committed = |rev: &str, path: &str| git::show_checked(host, root, rev, path).map_err(Skip::Unreadable);
    if staged {
        let (head, index) = (format!("HEAD:{orig}"), format!(":{rel}"));
        if object_sizes(host, root, &[&head, &index]).into_iter().any(over_cap) {
            return Err(Skip::TooLarge);
        }
        return Ok((committed("HEAD", orig)?, committed("", rel)?));
    }
    if over_cap(object_sizes(host, root, &[&format!(":{rel}")])[0]) {
        return Err(Skip::TooLarge);
    }
    let disk = working_text(host, root, rel)?;
    Ok((committed("", rel)?, disk))
}
