//! What a terminal is called when neither the person nor a profile named it: the coding agent in it, the program's own title,
//! the running command, the folder or the shell. Pure.

/// What is known about a terminal that has no name of its own.
#[derive(Default)]
pub struct Facts<'a> {
    /// The coding agent in front.
    pub agent: Option<&'a str>,
    /// The title the program in front set.
    pub title: Option<&'a str>,
    /// The command that has run long enough to be worth a name.
    pub command: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub shell: Option<&'a str>,
}

pub fn name(facts: &Facts) -> String {
    let title = facts.title.map(str::trim).filter(|title| !title.is_empty());
    if let Some(agent) = facts.agent {
        // Agents put a sign of their state before the title; the tab shows the state itself.
        let title = title.map(|title| title.trim_start_matches(|c: char| !c.is_alphanumeric() && !"/~([\"'“".contains(c))).filter(|title| !title.is_empty());
        return match title {
            Some(title) if title.to_lowercase().contains(&agent.to_lowercase()) => title.to_string(),
            Some(title) => format!("{agent}: {title}"),
            None => agent.to_string(),
        };
    }
    let command = facts.command.map(|command| command.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|command| !command.is_empty());
    let last_part = |path: &str| path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|part| !part.is_empty()).map(str::to_string);
    let folder = || facts.folder.map(|folder| last_part(folder).unwrap_or_else(|| folder.to_string()));
    let shell = || facts.shell.and_then(last_part);
    title.map(str::to_string).or(command).or_else(folder).or_else(shell).filter(|name| !name.is_empty()).unwrap_or_else(|| "terminal".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_surest_name_wins() {
        let mut facts = Facts { shell: Some("/bin/zsh"), ..Facts::default() };
        assert_eq!(name(&Facts::default()), "terminal");
        assert_eq!(name(&facts), "zsh");
        facts.folder = Some("/Users/ayşe/Projeler/İşler");
        assert_eq!(name(&facts), "İşler");
        facts.command = Some("npm  run\tdev");
        assert_eq!(name(&facts), "npm run dev");
        facts.title = Some(" vim: notlar.txt ");
        assert_eq!(name(&facts), "vim: notlar.txt");
        facts.agent = Some("Claude Code");
        assert_eq!(name(&facts), "Claude Code: vim: notlar.txt");
    }

    #[test]
    fn an_agents_title_loses_the_sign_of_its_state() {
        let named = |title| name(&Facts { agent: Some("Claude Code"), title: Some(title), ..Facts::default() });
        assert_eq!(named("✳ Claude Code"), "Claude Code");
        assert_eq!(named("⠐ Ödeme hatasını düzelt"), "Claude Code: Ödeme hatasını düzelt");
        assert_eq!(named("✳ "), "Claude Code");
    }

    #[test]
    fn folders_of_every_system() {
        let folder = |folder| name(&Facts { folder: Some(folder), ..Facts::default() });
        assert_eq!(folder("/"), "/");
        assert_eq!(folder("/srv/app/"), "app");
        assert_eq!(folder("C:/Users/a b"), "a b");
        assert_eq!(folder("C:\\Projeler\\Çalışma"), "Çalışma");
    }
}
