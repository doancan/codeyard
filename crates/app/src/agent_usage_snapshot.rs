//! Capture only the quota fields provided by an agent's session status line.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const CAPTURE_ARG: &str = "--capture-agent-usage";
pub(crate) const FILE_NAME: &str = "usage.json";
const MAX_INPUT: u64 = 1024 * 1024;
const MAX_SNAPSHOT: u64 = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Remaining {
    Percent(u8),
    Units(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Window {
    pub(crate) remaining: Remaining,
    pub(crate) duration_minutes: Option<u64>,
    pub(crate) bucket: Option<String>,
    pub(crate) resets_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub(crate) captured_at: i64,
    pub(crate) windows: Vec<Window>,
}

impl Snapshot {
    pub(crate) fn now(windows: Vec<Window>) -> Self {
        Self { captured_at: unix_now(), windows }
    }

    pub(crate) fn read(path: &Path) -> Option<Self> {
        let file = File::open(path).ok()?;
        if file.metadata().ok()?.len() > MAX_SNAPSHOT {
            return None;
        }
        let snapshot: Self = serde_json::from_reader(file.take(MAX_SNAPSHOT)).ok()?;
        (valid_time(snapshot.captured_at) && !snapshot.windows.is_empty() && snapshot.windows.len() <= 12).then_some(snapshot)
    }
}

pub(crate) fn valid_time(epoch: i64) -> bool {
    (0..=253_402_300_799).contains(&epoch)
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| d.as_secs().try_into().ok()).unwrap_or(0)
}

/// Executed by the CLI, before initializing Codeyard's UI or logging the input.
pub(crate) fn capture_status_line() -> io::Result<()> {
    let mut args = std::env::args_os().skip(2);
    let provider = args.next().and_then(|arg| arg.into_string().ok()).ok_or(io::ErrorKind::InvalidInput)?;
    let path = args.next().map(PathBuf::from).ok_or(io::ErrorKind::InvalidInput)?;
    if !matches!(provider.as_str(), "claude" | "antigravity") || !valid_destination(&path, &provider) || args.next().is_some() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut input = Vec::new();
    io::stdin().lock().take(MAX_INPUT + 1).read_to_end(&mut input)?;
    if input.len() as u64 > MAX_INPUT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let value = serde_json::from_slice::<Value>(&input)?;
    let now = unix_now();
    let windows = if provider == "claude" { claude_windows(&value) } else { antigravity_windows(&value, now) };
    if windows.is_empty() {
        return Ok(());
    }
    if let Some(previous) = Snapshot::read(&path)
        && previous.windows == windows
        && now.saturating_sub(previous.captured_at) < 30
    {
        return Ok(());
    }
    // This path belongs to a Codeyard-created account directory. Refuse to follow a substituted file.
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    crate::fsutil::write_private(&path, serde_json::to_vec(&Snapshot { captured_at: now, windows })?)
}

fn valid_destination(path: &Path, provider: &str) -> bool {
    let Some(home) = path.parent() else { return false };
    let Some(profiles) = home.parent() else { return false };
    let Some(provider_dir) = profiles.parent() else { return false };
    path.is_absolute()
        && path.file_name() == Some(OsStr::new(FILE_NAME))
        && home.file_name().and_then(OsStr::to_str).is_some_and(|name| name.parse::<u32>().is_ok())
        && profiles.file_name() == Some(OsStr::new("profiles"))
        && provider_dir.file_name() == Some(OsStr::new(provider))
        && provider_dir.parent().and_then(Path::file_name) == Some(OsStr::new("agents"))
}

fn claude_windows(value: &Value) -> Vec<Window> {
    [("five_hour", 300), ("seven_day", 10080)]
        .into_iter()
        .filter_map(|(id, minutes)| {
            let window = &value["rate_limits"][id];
            let used = window["used_percentage"].as_f64()?.clamp(0., 100.);
            Some(Window {
                remaining: Remaining::Percent((100. - used).floor() as u8),
                bucket: None,
                duration_minutes: Some(minutes),
                resets_at: window["resets_at"].as_i64().filter(|epoch| valid_time(*epoch)),
            })
        })
        .collect()
}

fn parse_reset_time(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if !(20..=35).contains(&bytes.len()) || bytes.last() != Some(&b'Z') {
        return None;
    }
    for (index, &byte) in bytes[..19].iter().enumerate() {
        let separator = match index {
            4 | 7 => Some(b'-'),
            10 => Some(b'T'),
            13 | 16 => Some(b':'),
            _ => None,
        };
        if !separator.map_or(byte.is_ascii_digit(), |value| byte == value) {
            return None;
        }
    }
    if bytes.len() > 20 && (bytes[19] != b'.' || !bytes[20..bytes.len() - 1].iter().all(u8::is_ascii_digit)) {
        return None;
    }
    crate::github::parse_iso(text).filter(|epoch| valid_time(*epoch))
}

fn antigravity_windows(value: &Value, now: i64) -> Vec<Window> {
    let Some(buckets) = value["quota"].as_object() else { return Vec::new() };
    buckets
        .iter()
        .filter_map(|(id, window)| {
            if id.is_empty() || id.len() > 80 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) || window["disabled"] == true
            {
                return None;
            }
            let remaining = if let Some(fraction) = window["remaining_fraction"].as_f64() {
                Remaining::Percent((fraction.clamp(0., 1.) * 100. + 1e-8).floor() as u8)
            } else {
                Remaining::Units(window["remaining_amount"].as_u64()?)
            };
            let resets_at = window["reset_time"].as_str().and_then(parse_reset_time).or_else(|| {
                let seconds = window["reset_in_seconds"].as_i64().filter(|seconds| *seconds >= 0)?;
                now.checked_add(seconds).filter(|epoch| valid_time(*epoch))
            });
            Some(Window { remaining, bucket: Some(id.replace(['-', '_'], " ")), duration_minutes: None, resets_at })
        })
        .take(12)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_reads_plan_limits_only_and_keeps_a_real_zero() {
        let payload = serde_json::json!({
            "context_window": {"remaining_percentage": 90},
            "rate_limits": {"five_hour":{"used_percentage": 23.5}, "seven_day":{"used_percentage": 100}}
        });
        let windows = claude_windows(&payload);
        assert_eq!(windows[0].remaining, Remaining::Percent(76));
        assert_eq!(windows[1].remaining, Remaining::Percent(0));
        assert!(claude_windows(&serde_json::json!({ "context_window": {"remaining_percentage": 90} })).is_empty());
    }

    #[test]
    fn antigravity_keeps_percentage_and_amount_buckets_without_identifiers() {
        let payload = serde_json::json!({
            "email": "example@example.invalid",
            "quota": {
                "claude-weekly":{"remaining_fraction":0.75,"reset_time":"2026-11-26T13:00:00Z"},
                "gemini-daily":{"remaining_amount":48},
                "hidden":{"disabled":true,"remaining_fraction":1}
            }
        });
        let windows = antigravity_windows(&payload, 0);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].remaining, Remaining::Percent(75));
        assert_eq!(windows[1].remaining, Remaining::Units(48));
        assert!(windows[0].resets_at.is_some());
        assert!(!serde_json::to_string(&Snapshot::now(windows)).unwrap().contains("example@"));
    }
}
