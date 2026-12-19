//! Reading the two texts of a changed file for the page. A working file that is there but cannot be read says why
//! instead of passing for a deletion.

use host::{Host, HostError};
use proto::{Error, Kind};

use super::list::Skip;
use crate::git;
use crate::i18n::t;

type Texts = (Option<String>, Option<String>);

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
    if staged {
        return Ok((git::show(host, root, "HEAD", orig), git::show(host, root, "", rel)));
    }
    let disk = working_text(host, root, rel)?;
    Ok((git::show(host, root, "", rel), disk))
}
