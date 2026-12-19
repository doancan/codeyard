//! Snippet variables (`$TM_FILENAME`, `${TM_SELECTED_TEXT:default}`, `$CURRENT_YEAR`…): what each one names, looked up in
//! a `SnippetContext` the editor fills when a snippet is expanded. Pure: the clock, the clipboard and the random text are
//! read by the editor and handed in.

/// What a snippet's variables are read from, as it was just before the snippet went in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnippetContext {
    /// The text the snippet replaces when it was selected (`Insert Snippet…` over a selection), else empty.
    pub selected_text: String,
    /// The line the snippet goes into and its 0-based index.
    pub current_line: String,
    pub line_index: usize,
    /// The word at the caret.
    pub current_word: String,
    /// The file's path as the editor names it (local or remote).
    pub path: String,
    pub clipboard: String,
    /// Now: seconds since 1970 (UTC) and the user's offset east of UTC in seconds.
    pub unix_secs: i64,
    pub utc_offset_secs: i64,
    /// A version 4 UUID; `RANDOM` and `RANDOM_HEX` take their digits from it as well.
    pub uuid: String,
    pub line_comment: Option<&'static str>,
    pub block_comment: Option<(&'static str, &'static str)>,
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

impl SnippetContext {
    /// The value of the variable `name`; `None` for a name that is no variable. An empty value (no selection) lets the
    /// snippet's default stand in.
    pub fn value(&self, name: &str) -> Option<String> {
        let (dir, file) = self.path.rsplit_once(['/', '\\']).unwrap_or(("", &self.path));
        let local = self.unix_secs + self.utc_offset_secs;
        let date = crate::texttools::iso_date(u64::try_from(local).unwrap_or(0));
        let (year, month, day) = (&date[0..4], &date[5..7], &date[8..10]);
        let month_name = month.parse::<usize>().ok().and_then(|m| MONTHS.get(m.wrapping_sub(1))).copied().unwrap_or_default();
        let day_name = DAYS[local.div_euclid(86_400).wrapping_add(4).rem_euclid(7) as usize];
        let seconds = local.rem_euclid(86_400);
        let hex: String = self.uuid.chars().filter(char::is_ascii_hexdigit).collect();
        Some(match name {
            "TM_SELECTED_TEXT" => self.selected_text.clone(),
            "TM_CURRENT_LINE" => self.current_line.clone(),
            "TM_CURRENT_WORD" => self.current_word.clone(),
            "TM_LINE_INDEX" => self.line_index.to_string(),
            "TM_LINE_NUMBER" => (self.line_index + 1).to_string(),
            "TM_FILENAME" => file.to_string(),
            "TM_FILENAME_BASE" => file.split_once('.').filter(|(base, _)| !base.is_empty()).map_or(file, |(base, _)| base).to_string(),
            "TM_DIRECTORY" => dir.to_string(),
            "TM_FILEPATH" => self.path.clone(),
            "CLIPBOARD" => self.clipboard.clone(),
            "CURRENT_YEAR" => year.to_string(),
            "CURRENT_YEAR_SHORT" => year[2..].to_string(),
            "CURRENT_MONTH" => month.to_string(),
            "CURRENT_MONTH_NAME" => month_name.to_string(),
            "CURRENT_MONTH_NAME_SHORT" => month_name.chars().take(3).collect(),
            "CURRENT_DATE" => day.to_string(),
            "CURRENT_DAY_NAME" => day_name.to_string(),
            "CURRENT_DAY_NAME_SHORT" => day_name.chars().take(3).collect(),
            "CURRENT_HOUR" => format!("{:02}", seconds / 3600),
            "CURRENT_MINUTE" => format!("{:02}", seconds / 60 % 60),
            "CURRENT_SECOND" => format!("{:02}", seconds % 60),
            "CURRENT_SECONDS_UNIX" => self.unix_secs.to_string(),
            "CURRENT_TIMEZONE_OFFSET" => {
                let (sign, off) = if self.utc_offset_secs < 0 { ('-', -self.utc_offset_secs) } else { ('+', self.utc_offset_secs) };
                format!("{sign}{:02}:{:02}", off / 3600, off / 60 % 60)
            }
            "RANDOM" => hex.chars().take(6).map(|c| char::from(b'0' + (c.to_digit(16).unwrap_or(0) % 10) as u8)).collect(),
            "RANDOM_HEX" => hex.chars().take(6).collect(),
            "UUID" => self.uuid.clone(),
            "LINE_COMMENT" => self.line_comment.or(self.block_comment.map(|(start, _)| start)).unwrap_or_default().to_string(),
            "BLOCK_COMMENT_START" => self.block_comment.map(|(start, _)| start).unwrap_or_default().to_string(),
            "BLOCK_COMMENT_END" => self.block_comment.map(|(_, end)| end).unwrap_or_default().to_string(),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-31 22:30:05 UTC is 2027-01-01 01:30:05 (a Friday) three hours east.
    fn context() -> SnippetContext {
        SnippetContext {
            selected_text: "çay".into(),
            current_line: "    let ağaç = 1;".into(),
            line_index: 4,
            current_word: "ağaç".into(),
            path: "/home/ayşe/proje/src/şablon.test.ts".into(),
            clipboard: "pano".into(),
            unix_secs: 1_798_756_205,
            utc_offset_secs: 3 * 3600,
            uuid: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".into(),
            line_comment: Some("//"),
            block_comment: Some(("/*", "*/")),
        }
    }

    fn value(name: &str) -> String {
        context().value(name).unwrap_or_else(|| panic!("{name} is a variable"))
    }

    #[test]
    fn text_and_place_variables() {
        assert_eq!(value("TM_SELECTED_TEXT"), "çay");
        assert_eq!(value("TM_CURRENT_LINE"), "    let ağaç = 1;");
        assert_eq!(value("TM_CURRENT_WORD"), "ağaç");
        assert_eq!(value("TM_LINE_INDEX"), "4");
        assert_eq!(value("TM_LINE_NUMBER"), "5");
        assert_eq!(value("CLIPBOARD"), "pano");
    }

    #[test]
    fn file_variables_split_the_path() {
        assert_eq!(value("TM_FILENAME"), "şablon.test.ts");
        assert_eq!(value("TM_FILENAME_BASE"), "şablon", "everything after the first dot goes");
        assert_eq!(value("TM_DIRECTORY"), "/home/ayşe/proje/src");
        assert_eq!(value("TM_FILEPATH"), "/home/ayşe/proje/src/şablon.test.ts");
        let dotfile = SnippetContext { path: "C:\\proje\\.env".into(), ..context() };
        assert_eq!(dotfile.value("TM_FILENAME_BASE").as_deref(), Some(".env"), "a leading dot is the name");
        assert_eq!(dotfile.value("TM_DIRECTORY").as_deref(), Some("C:\\proje"));
    }

    #[test]
    fn time_variables_are_local() {
        assert_eq!(value("CURRENT_YEAR"), "2027");
        assert_eq!(value("CURRENT_YEAR_SHORT"), "27");
        assert_eq!(value("CURRENT_MONTH"), "01");
        assert_eq!(value("CURRENT_MONTH_NAME"), "January");
        assert_eq!(value("CURRENT_MONTH_NAME_SHORT"), "Jan");
        assert_eq!(value("CURRENT_DATE"), "01");
        assert_eq!(value("CURRENT_DAY_NAME"), "Friday");
        assert_eq!(value("CURRENT_DAY_NAME_SHORT"), "Fri");
        assert_eq!((value("CURRENT_HOUR"), value("CURRENT_MINUTE"), value("CURRENT_SECOND")), ("01".into(), "30".into(), "05".into()));
        assert_eq!(value("CURRENT_SECONDS_UNIX"), "1798756205");
        assert_eq!(value("CURRENT_TIMEZONE_OFFSET"), "+03:00");
        let west = SnippetContext { utc_offset_secs: -(9 * 3600 + 30 * 60), ..context() };
        assert_eq!(west.value("CURRENT_TIMEZONE_OFFSET").as_deref(), Some("-09:30"));
        assert_eq!(west.value("CURRENT_DATE").as_deref(), Some("31"), "still the last day of the year there");
    }

    #[test]
    fn random_and_comment_variables() {
        assert_eq!(value("UUID"), "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d");
        assert_eq!(value("RANDOM_HEX"), "0a1b2c");
        assert_eq!(value("RANDOM"), "001122");
        assert_eq!((value("LINE_COMMENT"), value("BLOCK_COMMENT_START"), value("BLOCK_COMMENT_END")), ("//".into(), "/*".into(), "*/".into()));
        let css = SnippetContext { line_comment: None, ..context() };
        assert_eq!(css.value("LINE_COMMENT").as_deref(), Some("/*"), "without a line comment the block comment opens");
        let plain = SnippetContext { line_comment: None, block_comment: None, ..context() };
        assert_eq!(plain.value("BLOCK_COMMENT_END").as_deref(), Some(""));
    }

    #[test]
    fn other_names_are_no_variables() {
        assert_eq!(context().value("HOME"), None);
        assert_eq!(context().value("tm_filename"), None, "names are upper case");
    }
}
