//! The commands a person ran and the folders their shell was in, newest first, for *Terminal: Run Recent Command…* and
//! *Terminal: Go to Recent Directory…*. Shell integration says what was typed (OSC 133;B to 133;C) and where the shell is
//! (OSC 7); this keeps the lists short and without repeats, and turns them into the text typed at the prompt.

/// Most commands kept.
pub const MAX_COMMANDS: usize = 100;
/// Most folders kept.
pub const MAX_DIRS: usize = 50;
/// Longest command or folder kept (bytes): a pasted script is not something to run again from a list.
const MAX_ENTRY: usize = 4096;

/// Something a terminal saw that the lists keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Command(String),
    Dir(String),
}

/// Whether a command is kept: one line of text that does not start with a space (the shells' own way to keep a command
/// out of their history, used for ones that hold a secret).
pub fn keeps_command(command: &str) -> bool {
    !command.trim().is_empty() && !command.starts_with(' ') && command.len() <= MAX_ENTRY && !command.chars().any(char::is_control)
}

/// Whether a folder is kept: an absolute path (Unix, or a Windows drive or share in the `C:/…` form) on one line.
fn keeps_dir(dir: &str) -> bool {
    let windows = windows_dir(dir);
    (dir.starts_with('/') || windows) && dir.len() <= MAX_ENTRY && !dir.chars().any(char::is_control)
}

/// A drive folder (`C:/…`) as PowerShell's integration reports it.
fn windows_dir(dir: &str) -> bool {
    matches!(dir.as_bytes(), [d, b':', b'/', ..] if d.is_ascii_alphabetic())
}

/// The recent commands and folders of one workspace (its host and folder), newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentHistory {
    commands: Vec<String>,
    dirs: Vec<String>,
}

/// `value` moved (or added) to the front of `list`, which then holds at most `max`.
fn push_front(list: &mut Vec<String>, value: String, max: usize) {
    list.retain(|v| *v != value);
    list.insert(0, value);
    list.truncate(max);
}

impl RecentHistory {
    pub fn commands(&self) -> &[String] {
        &self.commands
    }

    pub fn dirs(&self) -> &[String] {
        &self.dirs
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.dirs.is_empty()
    }

    /// Note an entry; returns whether the lists changed (an entry that is not kept, or the newest one again, changes nothing).
    pub fn record(&mut self, entry: Entry) -> bool {
        let (list, value, max) = match entry {
            Entry::Command(c) if keeps_command(&c) => (&mut self.commands, c, MAX_COMMANDS),
            Entry::Dir(d) if keeps_dir(&d) => (&mut self.dirs, d, MAX_DIRS),
            _ => return false,
        };
        if list.first() == Some(&value) {
            return false;
        }
        push_front(list, value, max);
        true
    }

    pub fn to_json(&self) -> String {
        serde_json::json!({ "commands": self.commands, "dirs": self.dirs }).to_string()
    }

    /// The lists saved by `to_json`; anything unreadable is left out (an old or damaged entry starts empty).
    pub fn from_json(text: &str) -> Self {
        let value: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let list = |key: &str| -> Vec<String> {
            value.get(key).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
        };
        // Recorded oldest first, so the newest ends up in front and the limits and checks hold for edited files too.
        let mut history = Self::default();
        for c in list("commands").into_iter().rev() {
            history.record(Entry::Command(c));
        }
        for d in list("dirs").into_iter().rev() {
            history.record(Entry::Dir(d));
        }
        history
    }
}

/// How the shell that gets a `cd` reads its quotes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    /// bash, zsh, fish and the other Unix shells.
    Posix,
    PowerShell,
}

impl ShellKind {
    /// From the program a terminal launched (`None`: the host's default shell, which is PowerShell on Windows, the only
    /// shell integration there).
    pub fn of(shell: Option<&str>, windows_host: bool) -> Self {
        match shell {
            Some(program) => {
                let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_ascii_lowercase();
                if name.starts_with("pwsh") || name.starts_with("powershell") { Self::PowerShell } else { Self::Posix }
            }
            None if windows_host => Self::PowerShell,
            None => Self::Posix,
        }
    }
}

/// The quotes PowerShell reads as a single quote: the ASCII one and the typographic ones a path may hold.
const POWERSHELL_SINGLE_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

/// `text` for the inside of a PowerShell single-quoted string: every kind of single quote is doubled.
fn powershell_in_single(text: &str) -> String {
    text.chars().fold(String::with_capacity(text.len()), |mut out, c| {
        out.push(c);
        if POWERSHELL_SINGLE_QUOTES.contains(&c) {
            out.push(c);
        }
        out
    })
}

/// The command that changes the shell's folder to `dir`, to type at the prompt: `Set-Location` for PowerShell (and for a
/// Windows folder, which only PowerShell reports), else `cd` quoted so that bash, zsh and fish all read it as one word.
/// `None` for a folder that cannot be typed safely (a line break, or a backslash for a Unix shell: fish reads it inside
/// quotes as an escape).
pub fn cd_command(dir: &str, shell: ShellKind) -> Option<String> {
    if !keeps_dir(dir) {
        return None;
    }
    if windows_dir(dir) || shell == ShellKind::PowerShell {
        return Some(format!("Set-Location -LiteralPath '{}'", powershell_in_single(dir)));
    }
    if dir.contains('\\') {
        return None;
    }
    crate::terminal_paste::quote_path(dir, false).map(|q| format!("cd {q}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_keep_the_newest_first_without_repeats_up_to_the_limit() {
        let mut h = RecentHistory::default();
        for c in ["ls", "git status", "ls"] {
            h.record(Entry::Command(c.into()));
        }
        assert_eq!(h.commands(), ["ls", "git status"]);
        assert!(!h.record(Entry::Command("ls".into())), "the newest again changes nothing");
        for i in 0..150 {
            h.record(Entry::Command(format!("echo {i}")));
        }
        assert_eq!(h.commands().len(), MAX_COMMANDS);
        assert_eq!(h.commands()[0], "echo 149");
        assert_eq!(h.commands()[MAX_COMMANDS - 1], "echo 50", "the least recently used fall off");
        for i in 0..80 {
            h.record(Entry::Dir(format!("/d/{i}")));
        }
        assert_eq!(h.dirs().len(), MAX_DIRS);
    }

    #[test]
    fn secret_and_broken_commands_are_not_kept() {
        let mut h = RecentHistory::default();
        for c in [" export TOKEN=x", "", "   ", "a\nb", "a\rb", "tab\there", "\u{1b}[31m", &"x".repeat(MAX_ENTRY + 1)] {
            assert!(!h.record(Entry::Command(c.into())), "{c:?}");
        }
        for d in ["relative/dir", "", "/a\nb", "C:relative"] {
            assert!(!h.record(Entry::Dir(d.into())), "{d:?}");
        }
        assert!(h.is_empty());
        assert!(h.record(Entry::Command("echo 'İş ğüşöç' 🙂".into())), "Unicode is kept");
        assert!(h.record(Entry::Dir("C:/Users/Çağrı".into())));
    }

    #[test]
    fn the_lists_survive_a_round_trip_and_bad_saves_start_empty() {
        let mut h = RecentHistory::default();
        h.record(Entry::Command("cargo test -p app".into()));
        h.record(Entry::Command("echo \"ğ\" 'x'".into()));
        h.record(Entry::Dir("/home/ayşe/proje".into()));
        let back = RecentHistory::from_json(&h.to_json());
        assert_eq!(back, h);
        assert_eq!(back.commands()[0], "echo \"ğ\" 'x'");
        for bad in ["", "not json", "[]", "{\"commands\":3}", "{\"commands\":[1,null]}"] {
            assert!(RecentHistory::from_json(bad).is_empty(), "{bad}");
        }
        let edited = format!("{{\"commands\":[\" secret\",\"ok\",\"ok\"{}],\"dirs\":[\"rel\"]}}", ",\"x\"".repeat(200));
        let h = RecentHistory::from_json(&edited);
        assert_eq!(h.commands().len(), 2, "repeats and secrets are dropped: {:?}", h.commands());
        assert!(h.dirs().is_empty());
    }

    #[test]
    fn folders_become_a_cd_each_shell_reads_as_one_word() {
        let cd = |dir| cd_command(dir, ShellKind::Posix);
        assert_eq!(cd("/home/a/proj").as_deref(), Some("cd /home/a/proj"));
        assert_eq!(cd("/home/a/my dir").as_deref(), Some("cd '/home/a/my dir'"));
        assert_eq!(cd("/tmp/it's $HOME").as_deref(), Some("cd '/tmp/it'\\''s $HOME'"));
        assert_eq!(cd("/home/ayşe/İş ğü").as_deref(), Some("cd '/home/ayşe/İş ğü'"));
        assert_eq!(cd("C:/Users/O'Brien/Belgeler").as_deref(), Some("Set-Location -LiteralPath 'C:/Users/O''Brien/Belgeler'"));
        assert_eq!(cd("d:/"), Some("Set-Location -LiteralPath 'd:/'".into()));
        assert_eq!(cd("/a\\b"), None, "fish reads a backslash in quotes as an escape");
        assert_eq!(cd("/a\nb"), None);
        assert_eq!(cd("relative"), None);
        for dir in ["/x", "/a b", "/it's", "C:/a"] {
            assert!(!cd(dir).unwrap().contains(['\n', '\r']), "{dir}");
        }
    }

    /// PowerShell reads the typographic single quotes as quotes too: one in a folder name must not end the string.
    #[test]
    fn powershell_doubles_every_kind_of_single_quote() {
        let cd = cd_command("C:/x/a\u{2019}; Remove-Item -Recurse C:/y; \u{2018}", ShellKind::PowerShell).unwrap();
        assert_eq!(cd, "Set-Location -LiteralPath 'C:/x/a\u{2019}\u{2019}; Remove-Item -Recurse C:/y; \u{2018}\u{2018}'");
        for quote in ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'] {
            let cd = cd_command(&format!("C:/a{quote}b"), ShellKind::PowerShell).unwrap();
            assert_eq!(cd, format!("Set-Location -LiteralPath 'C:/a{quote}{quote}b'"));
        }
    }

    /// The quoting follows the terminal's shell, not the shape of the folder: PowerShell on Linux or a share path gets
    /// `Set-Location`, not the POSIX `'\''` idiom it would read as three strings.
    #[test]
    fn the_shell_decides_how_a_folder_is_quoted() {
        let ps = |dir| cd_command(dir, ShellKind::PowerShell);
        assert_eq!(ps("/home/a/it's").as_deref(), Some("Set-Location -LiteralPath '/home/a/it''s'"));
        assert_eq!(ps("//server/share/O'Brien").as_deref(), Some("Set-Location -LiteralPath '//server/share/O''Brien'"));
        assert_eq!(ps("/a\\b").as_deref(), Some("Set-Location -LiteralPath '/a\\b'"));
        assert_eq!(cd_command("//server/share/O'Brien", ShellKind::Posix).as_deref(), Some("cd '//server/share/O'\\''Brien'"));
        assert_eq!(ShellKind::of(Some("/usr/bin/pwsh"), false), ShellKind::PowerShell);
        assert_eq!(ShellKind::of(Some("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"), true), ShellKind::PowerShell);
        assert_eq!(ShellKind::of(Some("/bin/zsh"), false), ShellKind::Posix);
        assert_eq!(ShellKind::of(None, true), ShellKind::PowerShell);
        assert_eq!(ShellKind::of(None, false), ShellKind::Posix);
    }
}
