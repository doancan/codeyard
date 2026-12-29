//! The kitty keyboard protocol (sw.kovidgoyal.net/kitty/keyboard-protocol): what a program asks for, kept here instead of in
//! the parser. The parser's stack takes from its title stack when it is full, which can panic, and answers a query from
//! that stack alone, which is wrong after `CSI = … u`.

/// Ambiguous keys (Escape, Shift+Enter, Ctrl+I, …) come as escape codes.
pub const DISAMBIGUATE: u8 = 1;
/// Repeats and releases are told apart from presses.
pub const EVENT_TYPES: u8 = 2;
/// The shifted character comes with the key.
pub const ALTERNATE_KEYS: u8 = 4;
/// What a program can switch on. Not "every key as an escape code" (8) and "the text with it" (16): text comes from the
/// input method and has no key, so a program that relied on them would lose it. A query answers what is really on.
const SUPPORTED: u8 = DISAMBIGUATE | EVENT_TYPES | ALTERNATE_KEYS;

/// Most entries kept per screen; the oldest goes first.
const MAX_DEPTH: usize = 32;

/// What `CSI … u` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardRequest {
    /// `CSI > flags u`
    Push(u8),
    /// `CSI < count u`
    Pop(usize),
    /// `CSI = flags ; how u`: 1 sets all of them, 2 adds, 3 removes.
    Set { flags: u8, how: u16 },
    /// `CSI ? u`
    Query,
}

/// The flags of each screen: a full-screen program's do not reach the shell under it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyboardModes {
    main: Vec<u8>,
    alternate: Vec<u8>,
}

impl KeyboardModes {
    /// The flags in effect.
    pub fn flags(&self, alternate: bool) -> u8 {
        let stack = if alternate { &self.alternate } else { &self.main };
        stack.last().copied().unwrap_or(0)
    }

    /// Follows `request`; the answer to a query.
    pub fn apply(&mut self, request: KeyboardRequest, alternate: bool) -> Option<String> {
        let now = self.flags(alternate);
        let stack = if alternate { &mut self.alternate } else { &mut self.main };
        match request {
            KeyboardRequest::Push(flags) => {
                if stack.len() == MAX_DEPTH {
                    stack.remove(0);
                }
                stack.push(flags & SUPPORTED);
            }
            KeyboardRequest::Pop(count) => stack.truncate(stack.len().saturating_sub(count)),
            KeyboardRequest::Set { flags, how } => {
                let flags = match how {
                    1 => flags,
                    2 => now | flags,
                    3 => now & !flags,
                    _ => return None,
                } & SUPPORTED;
                match stack.last_mut() {
                    Some(top) => *top = flags,
                    None => stack.push(flags),
                }
            }
            KeyboardRequest::Query => return Some(format!("\x1b[?{now}u")),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_and_pops_keep_the_flags_of_each_screen() {
        let mut modes = KeyboardModes::default();
        modes.apply(KeyboardRequest::Push(5), false);
        assert_eq!((modes.flags(false), modes.flags(true)), (5, 0), "the other screen has its own");
        modes.apply(KeyboardRequest::Push(7), true);
        modes.apply(KeyboardRequest::Pop(1), true);
        assert_eq!((modes.flags(false), modes.flags(true)), (5, 0));
        modes.apply(KeyboardRequest::Pop(9), false);
        assert_eq!(modes, KeyboardModes::default(), "more than there are empties it");
    }

    #[test]
    fn a_query_answers_what_is_on_and_never_what_is_not_supported() {
        let mut modes = KeyboardModes::default();
        assert_eq!(modes.apply(KeyboardRequest::Query, false).as_deref(), Some("\x1b[?0u"));
        modes.apply(KeyboardRequest::Push(31), false);
        assert_eq!(modes.apply(KeyboardRequest::Query, false).as_deref(), Some("\x1b[?7u"));
        for (flags, how, now) in [(1, 1, 1), (6, 2, 7), (2, 3, 5), (0, 9, 5)] {
            modes.apply(KeyboardRequest::Set { flags, how }, false);
            assert_eq!(modes.flags(false), now, "= {flags} ; {how}");
        }
    }

    /// The parser's own stack takes from another one here, and panics when that is empty.
    #[test]
    fn a_program_that_only_pushes_loses_the_oldest_entries() {
        let mut modes = KeyboardModes::default();
        for i in 0..10_000 {
            modes.apply(KeyboardRequest::Push(if i % 2 == 0 { 1 } else { 5 }), false);
        }
        assert_eq!((modes.main.len(), modes.flags(false)), (MAX_DEPTH, 5));
    }
}
