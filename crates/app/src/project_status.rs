//! What a project needs from the person, read from every one of its terminals and its connection. No GPUI here: the rail
//! takes a snapshot of each terminal and asks.

use std::time::Duration;

use crate::terminal::{Activity, Finished, QUIET_GAP};

/// What a project needs from the person, most urgent first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Status {
    /// A program waits for an answer (the bell while a command runs, or a notification).
    Attention,
    /// The tool printed a usage-limit message.
    Limit,
    /// A command failed out of sight, the launcher's session ended with an error, or the SSH connection was lost.
    Failed,
    /// A command runs, or the agent printed something in the last few seconds.
    Running,
    /// A long command finished out of sight, or the launcher's session ended.
    Done,
    /// At the prompt, or no terminal.
    Idle,
}

impl Status {
    pub fn needs_you(self) -> bool {
        matches!(self, Self::Attention | Self::Limit | Self::Failed)
    }
}

/// The SSH connection when it is not up.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// Being made, or made again.
    Connecting,
    /// It failed: why.
    Lost(String),
}

/// What the status reads from one terminal.
pub struct TermSnapshot {
    /// Its program ended.
    pub exited: bool,
    /// How the program ended, when the host said.
    pub exit_code: Option<i32>,
    /// The agent launcher's session.
    pub launcher: bool,
    /// A finish or a call for the person not looked at yet.
    pub unseen: Option<Finished>,
    pub activity: Activity,
    /// How long since the program last printed something; `None` before it ever did.
    pub quiet_for: Option<Duration>,
    /// How long it has been at work: the running command of a shell, the current burst of output of the launcher's session.
    pub running_for: Option<Duration>,
    /// How long it has waited for the person since its program called (while that call is not seen).
    pub waiting_for: Option<Duration>,
}

impl TermSnapshot {
    /// What this terminal alone needs from the person.
    fn status(&self) -> Status {
        if self.exited {
            // A shell that ended is not a failure; the launcher's session ending is the agent's verdict. Ctrl+C (130) or a kill
            // (143) is the person quitting it, as for a command (terminal_marks.rs).
            return match (self.launcher, self.exit_code) {
                (false, _) => Status::Idle,
                (true, Some(0 | 130 | 143)) => Status::Done,
                (true, _) => Status::Failed,
            };
        }
        let finished = match self.unseen {
            Some(Finished::Attention) => Status::Attention,
            Some(Finished::Failed) => Status::Failed,
            Some(Finished::Succeeded) => Status::Done,
            None => Status::Idle,
        };
        finished.min(if self.working() { Status::Running } else { Status::Idle })
    }

    /// An agent runs as the terminal's program, so its output says whether it works; a shell says with OSC 133.
    fn working(&self) -> bool {
        match self.launcher {
            true => self.quiet_for.is_some_and(|quiet| quiet < QUIET_GAP),
            false => matches!(self.activity, Activity::Running(_)),
        }
    }
}

/// The project's status: the most urgent of its terminals, a lost connection and a usage limit (`limit`, read from the main
/// terminal). Also the first terminal that needs the person, to show on the way to the project.
pub fn project_status(terms: &[TermSnapshot], link: Option<&Link>, limit: bool) -> (Status, Option<usize>) {
    let worst = terms.iter().map(TermSnapshot::status).enumerate().min_by_key(|&(ix, status)| (status, ix));
    let mut status = worst.map_or(Status::Idle, |(_, status)| status);
    if limit {
        status = status.min(Status::Limit);
    }
    if matches!(link, Some(Link::Lost(_))) {
        status = status.min(Status::Failed);
    }
    let urgent = worst.filter(|&(_, term)| term == status && status.needs_you()).map(|(ix, _)| ix);
    (status, urgent)
}

/// How long the project has been at what its status says: while it runs, the longest running command or agent's current burst
/// (not the age of its session); while it waits, how long the terminal that waits has waited since its program first called
/// (an agent waiting for an answer is quiet, so its burst says nothing). `None` for any other status.
pub fn elapsed(terms: &[TermSnapshot], status: Status) -> Option<Duration> {
    let of_status = terms.iter().filter(|term| !term.exited && term.status() == status);
    match status {
        Status::Running => of_status.filter_map(|term| term.running_for.filter(|_| !term.launcher || term.working())).max(),
        Status::Attention => of_status.filter_map(|term| term.waiting_for).max(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> TermSnapshot {
        TermSnapshot {
            exited: false,
            exit_code: None,
            launcher: false,
            unseen: None,
            activity: Activity::Idle,
            quiet_for: None,
            running_for: None,
            waiting_for: None,
        }
    }

    fn running() -> TermSnapshot {
        TermSnapshot { activity: Activity::Running("cargo build".into()), ..shell() }
    }

    fn unseen(finished: Finished) -> TermSnapshot {
        TermSnapshot { unseen: Some(finished), ..shell() }
    }

    fn agent(quiet_secs: u64) -> TermSnapshot {
        TermSnapshot { launcher: true, quiet_for: Some(Duration::from_secs(quiet_secs)), ..shell() }
    }

    #[test]
    fn the_most_urgent_terminal_wins() {
        assert_eq!(project_status(&[running(), unseen(Finished::Attention)], None, false), (Status::Attention, Some(1)));
        assert_eq!(project_status(&[shell(), running()], None, false), (Status::Running, None), "only what needs you is walked to");
        assert_eq!(project_status(&[], None, false), (Status::Idle, None));
    }

    #[test]
    fn an_unseen_failure_in_any_tab_is_failed() {
        assert_eq!(project_status(&[shell(), unseen(Finished::Failed)], None, false), (Status::Failed, Some(1)));
        let ended = TermSnapshot { exited: true, exit_code: Some(1), ..shell() };
        assert_eq!(project_status(&[ended], None, false), (Status::Idle, None), "a plain shell that ended is not a failure");
        let crashed = TermSnapshot { exited: true, exit_code: Some(137), ..agent(0) };
        assert_eq!(project_status(&[crashed], None, false).0, Status::Failed, "the launcher's session ending with an error is");
    }

    #[test]
    fn an_unseen_long_success_is_done() {
        assert_eq!(project_status(&[unseen(Finished::Succeeded)], None, false), (Status::Done, None));
        let again = TermSnapshot { unseen: Some(Finished::Succeeded), ..running() };
        assert_eq!(project_status(&[again], None, false).0, Status::Running, "a new command in the same terminal outranks it");
        let ended = TermSnapshot { exited: true, exit_code: Some(0), ..agent(0) };
        assert_eq!(project_status(&[ended], None, false).0, Status::Done);
    }

    #[test]
    fn an_agent_quit_with_ctrl_c_is_done() {
        let quit = |code| TermSnapshot { exited: true, exit_code: Some(code), ..agent(0) };
        assert_eq!(project_status(&[quit(130)], None, false), (Status::Done, None));
        assert_eq!(project_status(&[quit(143)], None, false), (Status::Done, None));
        assert_eq!(project_status(&[quit(1)], None, false).0, Status::Failed, "other codes are still a failure");
    }

    #[test]
    fn a_lost_link_is_failed() {
        assert_eq!(project_status(&[shell()], Some(&Link::Lost("x".into())), false), (Status::Failed, None));
        assert_eq!(project_status(&[shell()], Some(&Link::Connecting), false), (Status::Idle, None));
    }

    #[test]
    fn an_agent_quiet_for_5s_is_idle() {
        assert_eq!(project_status(&[agent(6)], None, false).0, Status::Idle);
        assert_eq!(project_status(&[agent(1)], None, false).0, Status::Running);
        let silent = TermSnapshot { quiet_for: None, ..agent(0) };
        assert_eq!(project_status(&[silent], None, false).0, Status::Idle, "an agent that never printed does not work");
    }

    #[test]
    fn limit_outranks_failed_but_not_attention() {
        assert_eq!(project_status(&[unseen(Finished::Failed)], None, true), (Status::Limit, None));
        assert_eq!(project_status(&[unseen(Finished::Attention)], None, true), (Status::Attention, Some(0)));
        let order = [Status::Attention, Status::Limit, Status::Failed, Status::Running, Status::Done, Status::Idle];
        assert!(order.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn the_elapsed_time_is_the_running_command_or_the_agents_current_burst() {
        let secs = Duration::from_secs;
        let ran = |n| TermSnapshot { running_for: Some(secs(n)), ..running() };
        assert_eq!(elapsed(&[ran(10), ran(70)], Status::Running), Some(secs(70)), "the longest running command");
        let waiting = TermSnapshot { unseen: Some(Finished::Attention), waiting_for: Some(secs(40)), ..ran(300) };
        assert_eq!(elapsed(&[ran(70), waiting], Status::Attention), Some(secs(40)), "how long the terminal that waits has waited");
        let burst = |quiet| TermSnapshot { running_for: Some(secs(30)), ..agent(quiet) };
        assert_eq!(elapsed(&[burst(1)], Status::Running), Some(secs(30)), "an agent at work: its current burst");
        assert_eq!(elapsed(&[burst(9)], Status::Idle), None, "a quiet agent has no time to show");
        assert_eq!(elapsed(&[ran(70)], Status::Done), None);
    }

    /// Claude or Codex waiting for an answer is quiet by definition: the time is how long it has waited, not its last burst.
    #[test]
    fn a_waiting_agent_shows_how_long_it_has_waited() {
        let secs = Duration::from_secs;
        let waiting = TermSnapshot { unseen: Some(Finished::Attention), running_for: Some(secs(30)), waiting_for: Some(secs(95)), ..agent(60) };
        assert_eq!(project_status(std::slice::from_ref(&waiting), None, false).0, Status::Attention);
        assert_eq!(elapsed(&[waiting], Status::Attention), Some(secs(95)));
    }
}
