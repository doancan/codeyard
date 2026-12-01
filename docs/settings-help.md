# Settings help

Every row of the Settings page has a **?** button. It shows, in a small popup while the pointer is on it, an explanation in the interface language and the
facts of the setting: its key in `settings.jsonc`, the values it accepts and its default. Search looks in these texts too.

## Where the text lives

The explanations are data, not code. One file per language in `crates/app/locales/help/`:

| File | Language |
| --- | --- |
| `en.tsv` | English, the source (a setting that has no line in the current language shows this one) |
| `tr.tsv` | Türkçe |

A line is `setting key`, a TAB and the text; `\n` is a line break; a line starting with `#` is a comment. Example:

```
lsp.enabled	Turns language servers on or off. …\nWith this off the editor still highlights syntax.
```

A setting without a line still has its one-line description (`CATALOG` in `workbench_settings.rs`) and the facts, which the page
works out from the setting itself (`settings_help.rs`), so the **?** works for every setting.

## Adding or changing help

1. Add the line to `help/en.tsv`; the key must be a setting of the page (`CATALOG`).
2. Add the translation to every other file. Keep the words in backticks (values, keys) identical to the English: a test compares them.
3. Run `cargo test -p app settings_help`.

No Rust code changes. A **new language** adds `help/<code>.tsv` and one `help: include_str!(…)` in its `i18n::LANGUAGES` entry
(see [translating.md](translating.md)); the text of the facts (`Default: …`) is translated in the language's own `<code>.tsv`.

## Beta settings

A setting whose feature is still being tested carries a **beta** badge next to its title. The badge's tooltip and the last line of the
setting's **?** popup say what it means: the feature may change, misbehave or be removed. Screen readers hear "beta" before the
description, and `settings.md` marks the row **Beta.**

To mark a setting, wrap its entry in `CATALOG` (`workbench_settings.rs`) with `beta(...)`:

```rust
beta(e("myFeature.enabled", crate::i18n::tr("Enable my feature"), Kind::Bool)),
```

Take the wrapper off when the feature is released. A test (`a_beta_setting_shows_the_badge_and_says_what_it_means`) lists the beta
keys, so adding or removing one is a deliberate edit of that list. Then run `UPDATE_DOCS=1 cargo test -p app docs_reference`.
This is about a *setting*; a beta *build* of the app is `BETA=1 scripts/bundle-macos.sh` (see [releasing.md](releasing.md)).

## The list, the **?** and the theme row

- Each category in the list at the left has an icon (`category_icon` in `settings_page.rs`; a test checks that every category has its own
  embedded icon).
- The **?** shows its explanation as a small popup (`HelpTip`) while the pointer is on it and hides it when the pointer leaves. It is
  plain text: no close button, nothing opens inside the page. Screen readers get the same text as part of the setting's description.
- The theme row shows a *Dark* and a *Light* preview and every built-in theme as a dot with its name. Pointing at a theme shows it in the
  preview of its kind; a click applies it (`SettingsEvent::SetTheme`). The button under them opens the full picker (user and
  extension themes, keyboard and screen readers). The dots have one width so the names line up in columns.
- The file icon row (`workbench.iconTheme`) shows a card per icon set with a small file tree drawn in that set's icons
  (`icon_theme::file_icon_in` / `folder_icon_in`); a click writes the setting.

## Categories

The page groups settings by what they are about; the category of a key is decided in `settings_page::category_of`.
"Language & Region" holds the languages people write in (the interface language, spelling); "Development" holds language
servers, JSON/YAML schemas, `.http`, Emmet and the Rust and Cargo build settings; "Remote & Security" holds port forwarding, remote
Local History and Workspace Trust. A test checks that every setting of the page lands in a category.
