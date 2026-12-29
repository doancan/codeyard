//! What a project needs from the person, read from every one of its terminals and its connection. No GPUI here: the rail
//! takes a snapshot of each terminal and asks.

use std::time::Duration;

use crate::terminal::{Activity, Finished, QUIET_GAP};
use crate::terminal_status::AgentState;

/// What a project needs from the person, most urgent first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Status {
    /// A program waits for an answer (the bell while a command runs, a notification, or an agent that says so).
    Attention,
    /// The tool printed a usage-limit message.
    Limit,
    /// A command failed out of sight, the launcher's session ended with an error, or the SSH connection was lost.
    Failed,
    /// Something happens: a running command printed, or the agent's screen or conversation changed, in the last few seconds.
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
    /// What its program says about its own work: surer than how long it was quiet.
    pub agent: Option<AgentState>,
    /// How long since the program last printed something; `None` before it ever did.
    pub quiet_for: Option<Duration>,
    /// The launcher's session: how long since its conversation or one of its subagents' was last written; `None` when not
    /// known.
    pub transcript_quiet_for: Option<Duration>,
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
        // Looking at the question does not answer it.
        if matches!(self.agent, Some(AgentState::Waiting(_))) {
            return Status::Attention;
        }
        let finished = match self.unseen {
            Some(Finished::Attention) => Status::Attention,
            Some(Finished::Failed) => Status::Failed,
            // The CLI keeps running and can redraw after its final answer.
            Some(Finished::AgentTurn) => return Status::Done,
            Some(Finished::Succeeded) => Status::Done,
            None => Status::Idle,
        };
        finished.min(if self.working() { Status::Running } else { Status::Idle })
    }

    /// Whether something really happens here, not only runs: the program printed within `QUIET_GAP`. For the launcher's
    /// agent, also its conversation or a subagent's written within it (subagents and background work can keep the screen
    /// still); for a shell, only while a command runs (OSC 133), so a command that is merely alive (`sleep`, a REPL waiting
    /// for input, `tail -f` with nothing new) does not count.
    fn working(&self) -> bool {
        if let Some(agent) = self.agent {
            return agent == AgentState::Working;
        }
        let recent = |quiet: Option<Duration>| quiet.is_some_and(|quiet| quiet < QUIET_GAP);
        match self.launcher {
            true => recent(self.quiet_for) || recent(self.transcript_quiet_for),
            false => matches!(self.activity, Activity::Running(_)) && recent(self.quiet_for),
        }
    }
}

/// The project's status: the most urgent of its terminals, a lost connection and a usage limit (`limit`, read from the main
/// terminal). Also the first terminal that needs the person, to show on the way to the project: of those that call, one not
/// looked at yet.
pub fn project_status(terms: &[TermSnapshot], link: Option<&Link>, limit: bool) -> (Status, Option<usize>) {
    let seen = |ix: usize| terms[ix].unseen != Some(Finished::Attention);
    let worst = terms.iter().map(TermSnapshot::status).enumerate().min_by_key(|&(ix, status)| (status, seen(ix), ix));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_status::Need;

    fn shell() -> TermSnapshot {
        TermSnapshot {
            exited: false,
            exit_code: None,
            launcher: false,
            unseen: None,
            activity: Activity::Idle,
            agent: None,
            quiet_for: None,
            transcript_quiet_for: None,
        }
    }

    /// A command at work: it printed a moment ago.
    fn running() -> TermSnapshot {
        TermSnapshot { activity: Activity::Running("cargo build".into()), quiet_for: Some(Duration::from_secs(1)), ..shell() }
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
    fn an_agent_that_reports_its_work_is_believed() {
        let recent = Some(Duration::from_secs(1));
        let says = |agent| TermSnapshot { agent: Some(agent), quiet_for: recent, activity: Activity::Running("claude".into()), ..shell() };
        assert_eq!(project_status(&[says(AgentState::Working)], None, false), (Status::Running, None));
        assert_eq!(project_status(&[TermSnapshot { quiet_for: None, ..says(AgentState::Working) }], None, false), (Status::Running, None), "also when quiet");
        assert_eq!(project_status(&[says(AgentState::Idle)], None, false), (Status::Idle, None), "a redraw is not work");
    }

    /// Looked at and left without an answer: it still waits, and only its going on ends that.
    #[test]
    fn an_agent_waits_until_it_goes_on_not_until_it_is_seen() {
        let waits =
            |unseen| TermSnapshot { agent: Some(AgentState::Waiting(Need::Permission)), unseen, activity: Activity::Running("claude".into()), ..shell() };
        for seen in [None, Some(Finished::AgentTurn), Some(Finished::Attention)] {
            assert_eq!(project_status(&[shell(), waits(seen)], None, false), (Status::Attention, Some(1)), "{seen:?}");
        }
        assert_eq!(project_status(&[waits(None), unseen(Finished::Attention)], None, false).1, Some(1), "a call not seen yet is walked to first");
        let killed = TermSnapshot { exited: true, ..waits(None) };
        assert_eq!(project_status(&[killed], None, false).0, Status::Idle);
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
        let answered = TermSnapshot { unseen: Some(Finished::AgentTurn), ..agent(0) };
        assert_eq!(project_status(&[answered], None, false).0, Status::Done);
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

    /// A command that is only alive (`sleep 900`, a REPL or `tail -f` with nothing to say) does not work; one that prints does.
    #[test]
    fn a_shell_command_works_only_while_it_prints() {
        let quiet = TermSnapshot { quiet_for: Some(Duration::from_secs(60)), ..running() };
        assert_eq!(project_status(&[quiet], None, false).0, Status::Idle);
        assert_eq!(project_status(&[running()], None, false).0, Status::Running);
        let never = TermSnapshot { quiet_for: None, ..running() };
        assert_eq!(project_status(&[never], None, false).0, Status::Idle, "a command that never printed");
    }

    /// An agent whose screen is quiet still works while its conversation, or one of its subagents' conversations, was written
    /// a moment ago; waiting for the person outranks that.
    #[test]
    fn an_agent_works_while_its_conversation_or_a_subagent_is_written() {
        let subagents = TermSnapshot { transcript_quiet_for: Some(Duration::from_secs(2)), ..agent(60) };
        assert_eq!(project_status(&[subagents], None, false).0, Status::Running);
        let still = TermSnapshot { transcript_quiet_for: Some(Duration::from_secs(60)), ..agent(60) };
        assert_eq!(project_status(&[still], None, false).0, Status::Idle);
        let asking = TermSnapshot { unseen: Some(Finished::Attention), transcript_quiet_for: Some(Duration::from_secs(1)), ..agent(0) };
        assert_eq!(project_status(&[asking], None, false).0, Status::Attention);
        let shell = TermSnapshot { transcript_quiet_for: Some(Duration::from_secs(1)), ..shell() };
        assert_eq!(project_status(&[shell], None, false).0, Status::Idle, "a shell has no conversation of its own");
    }

    #[test]
    fn limit_outranks_failed_but_not_attention() {
        assert_eq!(project_status(&[unseen(Finished::Failed)], None, true), (Status::Limit, None));
        assert_eq!(project_status(&[unseen(Finished::Attention)], None, true), (Status::Attention, Some(0)));
        let order = [Status::Attention, Status::Limit, Status::Failed, Status::Running, Status::Done, Status::Idle];
        assert!(order.windows(2).all(|w| w[0] < w[1]));
    }
}
