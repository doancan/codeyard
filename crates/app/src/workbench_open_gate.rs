//! Which terminals of a server may have a file opened now (`workbench_remote_open`). Any program there can ask, also in a loop
//! or long after it was started, and a file that opens takes the keyboard: what the user types next goes into it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Files that one terminal gets opened within `MINUTE`; the command fails for more.
pub(super) const FILES_A_MINUTE: usize = 10;
const MINUTE: Duration = Duration::from_secs(60);
/// A terminal the user has just been in, or whose file they have just closed, still counts as the one they are in: one command
/// may open several files, and `git rebase` starts its next editor when the one before it ends.
const STILL_THERE: Duration = Duration::from_secs(2);

/// By the terminal's id.
#[derive(Default)]
pub(super) struct Gate(HashMap<u32, Asker>);

#[derive(Default)]
struct Asker {
    user_was_here: Option<Instant>,
    opened: Vec<Instant>,
    /// The user was told that it waits for them.
    announced: bool,
    /// The user was told that files were held back.
    limit_said: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Turn {
    Open,
    /// Not before the user goes to the terminal. `tell`: they do not know yet.
    Wait {
        tell: bool,
    },
    /// Too many. `tell`: this is the first one held back.
    Refuse {
        tell: bool,
    },
}

impl Gate {
    /// The user is in terminal `pty`, or has just closed a file it waited for.
    pub(super) fn user_is_at(&mut self, pty: u32, now: Instant) {
        let asker = self.0.entry(pty).or_default();
        (asker.user_was_here, asker.announced) = (Some(now), false);
    }

    /// The user was seen elsewhere: what terminal `pty` asks for waits from now on.
    pub(super) fn user_left(&mut self, pty: u32) {
        self.0.entry(pty).or_default().user_was_here = None;
    }

    /// What to do with a file that terminal `pty` asks for. `Open` counts as opened.
    pub(super) fn turn(&mut self, pty: u32, now: Instant) -> Turn {
        let asker = self.0.entry(pty).or_default();
        if asker.user_was_here.is_none_or(|at| now.saturating_duration_since(at) >= STILL_THERE) {
            return Turn::Wait { tell: !std::mem::replace(&mut asker.announced, true) };
        }
        asker.opened.retain(|at| now.saturating_duration_since(*at) < MINUTE);
        if asker.opened.len() >= FILES_A_MINUTE {
            return Turn::Refuse { tell: !std::mem::replace(&mut asker.limit_said, true) };
        }
        if asker.opened.is_empty() {
            asker.limit_said = false;
        }
        asker.opened.push(now);
        Turn::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(start: Instant, seconds: f32) -> Instant {
        start + Duration::from_secs_f32(seconds)
    }

    #[test]
    fn a_terminal_the_user_is_not_in_waits_and_says_so_once() {
        let (mut gate, start) = (Gate::default(), Instant::now());
        assert_eq!(gate.turn(1, start), Turn::Wait { tell: true });
        assert_eq!(gate.turn(1, after(start, 1.)), Turn::Wait { tell: false });
        gate.user_is_at(1, after(start, 5.));
        assert_eq!(gate.turn(1, after(start, 5.)), Turn::Open);
        assert_eq!(gate.turn(1, after(start, 6.)), Turn::Open, "the next file of the same command");
        assert_eq!(gate.turn(1, after(start, 8.)), Turn::Wait { tell: true }, "the user has gone on to something else");
        assert_eq!(gate.turn(2, after(start, 5.)), Turn::Wait { tell: true }, "another terminal gains nothing from it");
        gate.user_is_at(1, after(start, 9.));
        gate.user_left(1);
        assert_eq!(gate.turn(1, after(start, 9.)), Turn::Wait { tell: true });
    }

    #[test]
    fn a_loop_gets_a_few_files_a_minute_and_one_message() {
        let (mut gate, start) = (Gate::default(), Instant::now());
        let mut ask = |seconds: f32| {
            gate.user_is_at(1, after(start, seconds));
            gate.turn(1, after(start, seconds))
        };
        for _ in 0..FILES_A_MINUTE {
            assert_eq!(ask(0.), Turn::Open);
        }
        assert_eq!(ask(1.), Turn::Refuse { tell: true });
        assert_eq!(ask(2.), Turn::Refuse { tell: false });
        assert_eq!(ask(61.), Turn::Open);
        for _ in 1..FILES_A_MINUTE {
            assert_eq!(ask(61.), Turn::Open);
        }
        assert_eq!(ask(62.), Turn::Refuse { tell: true }, "a new minute, a new message");
    }
}
