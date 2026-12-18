//! `editor.multiCursorModifier`: which key a mouse click holds to add a cursor, and which one it leaves for "go to
//! definition". The click decision is pure so both values are tested without a window.

/// `editor.multiCursorModifier`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MultiCursorModifier {
    /// Alt-click adds a cursor, Cmd/Ctrl-click goes to the definition.
    #[default]
    Alt,
    /// Cmd/Ctrl-click adds a cursor, Alt-click goes to the definition.
    CtrlCmd,
}

impl MultiCursorModifier {
    pub const CHOICES: [&'static str; 2] = ["alt", "ctrlCmd"];

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "alt" => Some(Self::Alt),
            "ctrlCmd" => Some(Self::CtrlCmd),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alt => "alt",
            Self::CtrlCmd => "ctrlCmd",
        }
    }

    /// What a left click with these modifiers does. `secondary` is Cmd (macOS) or Ctrl (elsewhere).
    pub fn click(self, secondary: bool, alt: bool, shift: bool) -> Click {
        if alt && shift {
            return Click::ColumnSelect;
        }
        let (add, link) = match self {
            Self::Alt => (alt, secondary && !alt),
            Self::CtrlCmd => (secondary, alt && !secondary),
        };
        match (add, link, shift) {
            (true, _, false) => Click::AddCursor,
            (false, true, false) => Click::GoToDefinition,
            _ => Click::Select,
        }
    }
}

/// What a left click does besides placing the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Add (or remove) a cursor, no drag selection.
    AddCursor,
    /// Open the link or go to the definition under the pointer.
    GoToDefinition,
    /// Start a column (box) selection.
    ColumnSelect,
    /// A normal click: place the cursor, extend with Shift, select a word or line with more clicks.
    Select,
}

#[cfg(test)]
mod tests {
    use super::*;
    use Click::*;
    use MultiCursorModifier::*;

    /// (secondary, alt, shift) → what each setting does.
    #[test]
    fn alt_is_the_default_and_keeps_todays_clicks() {
        assert_eq!(MultiCursorModifier::default(), Alt);
        assert_eq!(Alt.click(false, false, false), Select);
        assert_eq!(Alt.click(false, true, false), AddCursor);
        assert_eq!(Alt.click(true, false, false), GoToDefinition);
        assert_eq!(Alt.click(true, true, false), AddCursor, "Alt wins over Cmd/Ctrl");
        assert_eq!(Alt.click(true, false, true), Select, "Cmd/Ctrl+Shift extends the selection");
        assert_eq!(Alt.click(false, false, true), Select);
    }

    #[test]
    fn ctrl_cmd_swaps_the_two_clicks() {
        assert_eq!(CtrlCmd.click(false, false, false), Select);
        assert_eq!(CtrlCmd.click(true, false, false), AddCursor);
        assert_eq!(CtrlCmd.click(false, true, false), GoToDefinition);
        assert_eq!(CtrlCmd.click(true, true, false), AddCursor, "Cmd/Ctrl wins over Alt");
        assert_eq!(CtrlCmd.click(true, false, true), Select);
        assert_eq!(CtrlCmd.click(false, false, true), Select);
    }

    #[test]
    fn column_select_is_alt_shift_for_both_settings() {
        for m in [Alt, CtrlCmd] {
            assert_eq!(m.click(false, true, true), ColumnSelect, "{m:?}");
            assert_eq!(m.click(true, true, true), ColumnSelect, "{m:?} with Cmd/Ctrl held");
        }
    }

    #[test]
    fn the_names_round_trip_and_unknown_names_are_rejected() {
        for m in [Alt, CtrlCmd] {
            assert_eq!(MultiCursorModifier::parse(m.as_str()), Some(m));
            assert!(MultiCursorModifier::CHOICES.contains(&m.as_str()));
        }
        assert_eq!(MultiCursorModifier::parse("ctrl"), None);
        assert_eq!(MultiCursorModifier::parse(""), None);
    }
}
