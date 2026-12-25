# Translations

LookinFiles uses gettext. The source strings are English; each translation is
a catalog `po/<lang>.po` (`fr`, `de`, `pt_BR`...). Building needs `msgfmt`
(package `gettext`); without it the application builds and runs in English.

## Marking strings (`rust/lookin/src/gettext.rs`)

`make pot` reads the Rust files as C, with these keywords: write the English
text as a literal `"..."` on the line of the call, never `tr(label)` of a
variable.

| Case | Write |
|------|-------|
| Text shown to the user | `tr("Copy path")` (a `String`) |
| A `&'static str`, kept for the life of the program | `tr_static("Name")` |
| Same English word, two meanings | `ctr_static("sort order", "Name")` |
| A count | `ntr("%u file", "%u files", n)`, its numbers through `glib::printf_u()` |
| Note for translators | `// TRANSLATORS: ...` on the line above |
| Entry of a static table | `N_("Name")` in the table, translated where it is shown |
| Shortcut table (`help.rs`) | `N_()` on sections and descriptions; keys stay as written, except mouse actions and words: `nc("key", "Right-click")` |

Rules:

- Translate whole sentences with placeholders, never pieces glued together:
  `glib::printf_s(&tr("Delete %s?"), name)`, not `"Delete " + name + "?"`.
  Use numbered placeholders (`%1$s`, `%2$d`) when a sentence has more than one,
  so a translation can reorder them.
- Never translate identifiers, config keys, file names, command-line
  options, key names (`Ctrl+Q`), event names or log messages meant for bug
  reports.
- In Pango markup, translate first and escape the translation:
  `g_markup_printf_escaped("<b>%s</b>", _("Name"))`.
- Leave room: German and French are about 30% longer than English.
- Write a translated string on one line: xgettext reads Rust as C, where a
  `\` at the end of a line keeps the indentation of the next one in the
  msgid, so it no longer matches the text.
- Translate each string of a choice, `if c { tr("A") } else { tr("B") }`:
  of `tr(if c { "A" } else { "B" })` xgettext takes only `"A"`. Same for a
  `match`, and for a string kept in a variable or a table (mark those with
  `N_()` / `nc()`).

## Wrappers are keywords

A function or a `let` closure that passes one of its parameters to `tr()`,
`ntr()`, `ctr()`, `tr_static()`... (or to another such wrapper), like the
`tr_cstr(msgid) -> CString` of some modules, translates what its callers
give: its name must be a keyword of `XGETTEXT_FLAGS` in the Makefile, with
the positions of the msgid arguments (`--keyword=count_text:1,2` for a
singular and a plural, `:1c,2` for a context), or `make pot` silently
leaves its strings out. Give a wrapper a name no other function of the code
has (`diff_bar_button`, not `bar_button`): a keyword takes every call of
that name. `make check` runs `tools/check_tr_keywords.py`, which finds the
wrappers and fails on one that is not a keyword, on a string cut over lines
and on a choice inside a call; a wrapper meant for run-time msgids only
goes into its `NOT_KEYWORDS`, with the reason.

## Commands

```bash
make pot          # po/lookinfiles.pot from the marked strings (xgettext)
make po-update    # merge the template into every po/<lang>.po (msgmerge)
make              # also compiles po/*.po into build/locale/
LC_ALL=fr_FR.UTF-8 ./lookinfiles   # run in French (the locale must be installed)
UI_LANGUAGE=fr make ui-shots       # UI scenario in French (default: English)
```

The template `po/lookinfiles.pot` is generated, not committed.

## Status

| Language | Catalog | Covered |
|----------|---------|---------|
| French | `po/fr.po` | command line, top bar, status bar, explorer context menu, Deep Search tab, workspace menu, layout switcher, new / rename / trash dialogs, Preferences, keyboard shortcuts panel (`help.rs`), sidebar and its views (bookmarks, notes, remote, games list), editor tab menu and Notepad mode, find bar, Search in Files, References, Search and Problems tabs, Build tab, tasks (F7) and LaTeX compilations, Git tab (commit list, relative dates, stage, unstage, discard and the commit box), command palette, formatting and code actions, the debugger (Debug tab, messages), preview core (sidebar row summaries, directory preview, images, PDF, audio, video, archive rows), Appearance page (themes and fonts), code navigation (definition jumps, help cards, symbols picker, tagbar), Quick Open, Canvas notes (toolbars, properties panel, crop dialog), browser tabs, workspace layouts dialog, undo of renames and trash moves, terminal start errors, file type names in the status bar, the frames of the preview format cards, the binary file cards (ELF, Java class, WebAssembly, Python bytecode, TeX fonts, packet captures, torrents, fonts, Apache Parquet), the certificate, calendar, contact, desktop entry, JSON, diff, SQLite, gettext, manual page and mail cards, the documents, spreadsheets, presentations and archives (Office, OpenDocument, EPUB, RTF, ZIP, tar...), photo details, and the Load Whole File bar, the System Monitor (top bar chart and tab), the Diagnostics tab, the top bar clock and timer, Help tab and the whole user guide (`docs/l10n/fr/`) |

Left in English on purpose: file contents created for the user
(welcome note, note templates, the default "General" notebook), the game
description sheets and the games themselves, and the Emacs, Org-mode and Vim
minibuffer and echo messages (they mimic those editors, whose words the users
of these modes know), the reference pages linked from the user guide
(`docs/keyboard.md`, `docs/previews.md`, `docs/configuration.md`), and what git itself prints in the Git tab (the commit
diff and its `--stat` summary, the detached HEAD name).

## The user guide

The guide of the Help tab (`docs/user-guide/`) is translated page by page,
not with gettext: `docs/l10n/<lang>/user-guide/<page>.md`, with the same
file names. `make` builds them into the binary (`guide-l10n` resource), and
the Help tab shows each page in the first of the user's languages that has
it (`user_guide_read_localized()`), else in English.

- Translate every page: `make test` (`/user_guide/translations`) fails on a
  missing page, a page the English guide lacks, or a broken link.
- Keep the links as in English (`editor.md`, `../keyboard.md`): page names
  are never translated. An anchor follows the translated heading
  (`#rechercher-par-nom`), except into the reference pages, which stay in
  English (`../keyboard.md#editor-tabs`).
- Key names, commands, paths and code blocks stay as written; UI labels use
  the words of `po/<lang>.po`.
- When an English page changes, change its translation in the same commit.

## Adding a language

1. `make pot`
2. `msginit -i po/lookinfiles.pot -o po/<lang>.po -l <lang>.UTF-8 --no-translator`
3. Translate the `msgstr` entries; `make` checks the catalog (`msgfmt --check`).
4. Optionally, the user guide: every page of `docs/user-guide/` into
   `docs/l10n/<lang>/user-guide/` (see above).

## Where the catalogs are found

`i18n::locale_dir()` takes the first existing directory among:
`$LOOKINFILES_LOCALEDIR`, `<exe dir>/build/locale` (source tree),
`<exe dir>/share/locale` (Windows portable folder),
`<exe dir>/../share/locale` (installed, AppImage), then `$(PREFIX)/share/locale`.
`make install` installs them in `$(PREFIX)/share/locale/<lang>/LC_MESSAGES/`.
