# The preview panel

Select a file in the explorer and the **Preview** tab shows it at once,
looking as close as possible to what the program made for that format would
show. Nothing to install: the formats are read by LookinFiles itself (PDF
pages need poppler, see [Getting started](getting-started.md#installing)).

Selecting a file, or clicking the one already selected, always brings the
**Preview** tab back in front, whatever tab was shown (an editor tab, Git,
Disk Usage, Deep Search, System Monitor...). To edit the file, double-click it or press
`Enter`.

The full list of formats and their limits is in
[Supported previews](../previews.md). This page explains how to use the
panel.

## What you see

| File | Preview |
|---|---|
| Text and source code | Syntax highlighting, line numbers for code, git change bars |
| Markdown | Rendered like a web page: headings, lists, task lists, tables, code blocks, images, TeX formulas (`$...$`, `$$...$$`, `\(...\)`, `\[...\]`, math environments, ```` ```math ```` blocks) |
| HTML, Org-mode | Rendered; Org-mode is interactive (see below) |
| Images | Fitted to the panel, with camera, exposure, date and GPS details |
| PDF | Pages |
| Video and audio | A player |
| Word, OpenDocument text | The pages, as printed: page size and margins, header and footer, fonts, colours, lists, tables and pictures (`+` / `-` zoom) |
| RTF | The document, with its fonts, colours, lists and tables |
| Spreadsheets (`.xlsx`, `.ods`, `.xls`), CSV | A grid with column letters |
| Presentations (`.pptx`, `.ppt`, `.odp`) | The slides, one by one, with speaker notes |
| Mail (`.eml`, `.msg`) and mailboxes | The headers, the text, the attachments; remote images are never loaded |
| JSON, XML, TOML, YAML, logs, diffs, man pages, calendars, contacts | Formatted and coloured |
| Archives (`.zip`, `.tar.gz`, `.deb`...) | The list of files, with sizes and dates |
| Certificates and keys | Subject, issuer, validity, fingerprints |
| Fonts | Names, details and samples |
| Programs and libraries (ELF) | Architecture, linked libraries, exported symbols |
| SQLite databases | Tables and views with their columns and first rows, sorted and filtered (opened read-only) |
| Apache Parquet files | The first 100 rows as a table, then the schema, row groups and metadata |
| Anything else | A hex dump of the first 64 KB |
| A folder | Totals, file types, git changes, every entry, and its README rendered below |

The type comes from the content of the file, not only from its name: a
script without an extension or a `.txt` that is really a ZIP gets the right
preview. The bar at the bottom of the preview shows the name, the type, the
size and the detected text encoding.

## Sort and filter a table

A CSV or TSV file, a spreadsheet (`.xlsx`, `.ods`, `.xls`) and an SQLite
database have a bar above their table:

- A file with several sheets or tables shows them all, one below the other.
  The first list of the bar shows one alone, or **All Sheets** (**All Tables**)
  again. Each one has its own order; the filter is for all of them, and those
  without a row found are left out of the page.
- **Filter the rows** keeps the rows with a cell that holds the text, in any
  case. `Tab` goes there from the table, `Enter` or `Esc` comes back.
- Click a column header to sort by it: ascending, descending, then the order
  of the file again. The list and the arrow button of the bar do the same for
  a table shown alone. Numbers sort as numbers, and empty cells come last.

In a spreadsheet, the first row stays at the top when it names every column;
click a letter or a name to sort. Without such a row (a title comes first, a
column has no name), all rows are sorted, titles and totals too.

The numbers on the left stay those of the file. All of the file is sorted
and filtered, up to 50 MB for a CSV; for a CSV on a remote machine, only the
part already read (the preview says so). A database is read for five seconds
at most: past that, the preview says how many rows it read. The first 1,000
rows of the result are shown (fewer of each sheet or table when more than ten
are on the page). The order and the filter are kept for each file until you
quit, and the file itself is never changed.

## Rendered and raw views

`m` switches between the rendered view and the raw one:

- JSON, XML: tree ↔ indented text;
- TOML, YAML: tree ↔ as written;
- Markdown, HTML, Org, CSV, XML, TOML, YAML, diffs, logs: rendered ↔ source text;
- images: fitted ↔ actual size;
- PDF, Word, OpenDocument text: pages ↔ text;
- video and audio: player ↔ file details;
- documents, archives, certificates, programs: summary ↔ hex dump.

## Moving in the preview

Click in the preview or press `Alt+Right` to give it the focus. Then:

| Action | Every mode | Vim | Emacs |
|---|---|---|---|
| Scroll a line | `Down` / `Up` | `j` / `k` | `C-n` / `C-p` |
| Scroll a page | `Page Down` / `Page Up` | `Ctrl+F` / `Ctrl+B` | `C-v` / `M-v` |
| Start / end | `Home` / `End` | `gg` / `G` | `M-<` / `M->` |
| Search in the content | `Ctrl+F` (Notepad) | `/`, `n` / `N` | `C-s` / `C-r` |

`o` (or `Ctrl+K Ctrl+O`, as in the editor) shows the **tagbar**: the
headings of a Markdown, HTML, Org, Word (`.docx`, `.doc`: in their text
view, `m`), OpenDocument or EPUB file, or the bookmarks of a PDF, beside the text,
nested by level; for source code, its functions, types... found by the
built-in scanner (no language server), grouped by kind (`s`: file order).
It follows the scrolling; a click or `Enter` scrolls to a heading or symbol,
`Esc` returns to the text, `q` hides it. Once turned on it appears in every
preview of the workspace that has headings or symbols; each workspace keeps
its own choice, and new workspaces and the next start follow the last one
made with `o` (also in Preferences, Editor page, which sets every
workspace). **Tagbar** in the right-click menu of the Preview
tab toggles it for the current workspace only, not kept. In a large file, only
the part first shown is listed.

The right-click menu of the Preview tab copies the previewed file's name
(**Copy Name**), its path from the root of its git repository (**Copy Git
Relative Path**, only inside a repository) or its absolute path (**Copy
Path**).

`e` opens the previewed text file in an editor tab; `t` (Vim) or `C-o`
(Emacs) opens it in the dedicated editor panel.

On the right, the **minimap** shows the whole document in small, with the
git change bars along its edge. Click or drag in it to scroll. To hide it
(and get the scrollbar back), turn off **Minimap** in the right-click
menu of the Preview tab (the current workspace only, not kept), or untick
**Show the minimap** in the Preferences, Editor page (every minimap and
workspace, kept).

## Images and PDF

- `+` / `-` zoom in and out, `0` goes back to the fitted size;
  `Ctrl+wheel` zooms too.
- Right-click an image and choose **Copy Image** to put the whole image
  in the clipboard.
- In a PDF, `Page Down` / `Page Up` go to the next and previous page, and
  `Ctrl+G` (Emacs: `M-g g`) asks for a page number, as does **Go to Page…**
  in the right-click menu.
- The search of the preview works on the pages of a PDF, from the page shown
  on, and highlights the matches.
- Drag over a PDF page to select its text, over several pages too; a double
  click takes a word, a triple click a line. `Ctrl+C` or `y` copies it. A
  scanned document has no text to search or select.

## Video and audio

`Space` or `p` plays and pauses, `Left` / `Right` seek 5 seconds back /
forward in a video (also from the explorer, on the video shown). The player
also has its own controls.

`Enter` on a video opens it in a **Video** tab of the editor panel instead,
where it plays: drag the tab like an editor tab (another pane, a split, the
preview panel). In the tab, `Space` plays and pauses, `Left` / `Right` seek
5 seconds, `Home` goes back to the start, `a` / `s` switch to the next audio
track / subtitles, `Ctrl+W` closes it.

When a video has several audio tracks (languages) or subtitles, the player
shows **Audio** and **Subtitles** buttons (under the title in the preview, in
the bottom bar of a Video tab) to choose them. Subtitle files beside the video
with the same name (`Movie.srt`, `Movie.fr.srt`; `.srt`, `.ass`, `.ssa`,
`.vtt`) are listed with those of the file, and the first one is shown from the
start. This needs a build with GStreamer (`make deps`).

## Mailboxes

A mailbox (Thunderbird `Inbox`, `.mbox`...) first shows the list of its
messages; `Page Down` / `Page Up` step from the list into each message and
back. Maildir and MH folders show their newest messages instead of their
`cur` / `new` / `tmp` subfolders.

## Org-mode files

The Org-mode preview can be used without opening an editor:

| Key or mouse | Action |
|---|---|
| `Tab` / click on a heading | Fold or unfold the heading |
| `Shift+Tab` | Cycle the visibility of the whole file |
| `t` / click on the keyword | Cycle the TODO keyword (`TODO` → `DONE` → none, or the file's `#+TODO:` keywords) |
| `Space`, `Enter` / click | Tick or untick a checkbox (parents and `[n/m]` counters follow) |
| Click on a link | Open it |

The changes are saved to the file. See [Org-mode](org-mode.md) for editing.

## JSON, XML, TOML and YAML files

JSON is shown as a tree of keys and values in two columns: each key
indented by its depth, the value coloured by its type, and each object or
array with its number of keys or items and a ▾ / ▸ twisty that a click
folds or opens (`m` shows the JSON indented and coloured instead). XML is
shown the same way: the attributes (`@id`), elements (`entry[2]`), texts
(`#text`), CDATA sections and comments of each element under it, an element
holding only a text as a value (`m`: the XML indented and coloured). YAML
and TOML are trees too (`m`: as written and coloured, with their comments;
a TOML table holds the tables under it, an array of tables its entries).
Their
outer keys, elements or tables are in the tagbar (`o`). `Tab` folds or
opens the object, array, element, table, mapping or sequence at the cursor
(on a line of values or text: the one around it), highlighted with the
cursor line, and a
folded one shows how many keys, items or elements it has; a TOML table
folds with the tables under it (`[servers.alpha]` under `[servers]`).
`Shift+Tab` shows the outer members only, then two levels, then everything.
A document too long to show open starts folded below the deepest level that
fits. The folds of each file are kept until LookinFiles quits.

The bar at the bottom shows the path of the value at the cursor, such as
`$.servers[2].host` in JSON, `/feed/entry[2]/title` in XML,
`servers.alpha.ip` in TOML or `jobs.build.steps[1].run` in YAML (`[1].kind`
in the second document of a file of several); `y` (or **Copy Value Path** in the
right-click menu of the Preview tab) copies it. A file over 512 KB shows its first 64 KB, the
values open there ending with `…`; **Load Whole File** shows all of it. A
file that is not valid JSON, XML or TOML, or YAML with tabs in its
indentation or complex `?` keys, is shown as text.

## Large files

Text files over 512 KB show their first 64 KB, and the next parts load as
you scroll down (up to 8 MB). A PDF shows its first 20 pages (in text
mode, its first 64 KB of text) and a presentation draws its first 20
slides, listing the others. **Load Whole File**, in the bar above such a
preview, shows all of it (asking first above 64 MB, or above 100 pages or
slides). Long documents stop after 256 KB of text, and
the preview says so when a limit is reached. Moving to another file cancels
a preview that is still loading.

## Source code

`Ctrl+Click` on a name in the preview of a source file opens the file where
that name is defined (see [code navigation](code-navigation.md)).

When the previewed file changes on disk, the preview reloads by itself,
staying on the line it showed. When the file is open in an editor beside
the preview, the preview follows the editor's cursor: its line (in the
rendered Markdown and Org too) is shown at the height of the cursor when it
moves. Saving leaves the preview where it is.

## System Monitor

On Linux and Windows, the top bar shows a small chart of the CPU use over
the last minute, with its last value; its tooltip adds the load average
(Linux) and the memory in use. A click on it opens the **System Monitor** tab in the preview
panel (another click closes it):

- **CPU** (and a bar per core), **Memory** (and swap), **Load Average**,
  **Network** (received and sent) and **Disk I/O** (read and written), each
  with a chart of the last two minutes, updated every second;
- the mounted **Filesystems**, with how full each one is;
- the **Processes**, by CPU use at first: click a column header to sort by
  it. The CPU of a process counts 100% for one full core. The field above
  the list keeps only the processes whose name, user or PID hold every word
  typed, and conditions on the values: `cpu>10`, `mem>100M` (`K`, `M`, `G`;
  a number alone counts in MB), `threads>=50`, with `>`, `>=`, `<` or `<=`;
  `firefox mem>500M` gives the Firefox processes over 500 MB. A process
  stays shown for three seconds once its values no longer match, and as
  long as it is selected, so the list does not blink. `Ctrl+F`, `/` in Vim
  mode or `C-s` in Emacs mode go to the field from the list; `Esc` empties
  it.

On Windows there is no load average card and no process state; the
filesystems are the fixed and removable drives, and the processes of other
users (services) show no CPU, memory or user unless the application runs
as administrator.

When the workspace is connected to a [remote machine](remote.md), the tab
shows that machine (its name heads the tab): it is read once a second over
SSH, through the connection opened when connecting, and must be a Linux.
Going back to local files shows this machine again; the top bar chart always
shows this machine.

The tab only shows: it never stops or changes a process. The processes and
filesystems are read only while the tab is on screen. `Ctrl+W` or a middle
click on the tab closes it.

## Disk Usage

`Shift+S` in the explorer (or **Disk Usage** in the right-click menu of a
folder, or the **Disk Usage** button in the top right corner of a
folder's preview, next to **Search**, which opens the
[deep search](search.md#deep-search-shiftf)) opens the **Disk Usage** tab in the preview panel: how much room
the folder and everything below it take. On a file, it is the file's
folder.

The folder is read in the background: a bar shows how far the reading is
(the folders done out of all of them, or, for the top of a disk, the part
of its used space read so far), with the files, folders and bytes counted
so far; the folders already read are listed as they come. `Escape` (or the
**Stop** button) stops the reading and keeps what was read; `F5` reads the
folder again.

Then the list shows the folders and the largest files of the folder, the
largest first, each with its share of the folder, its size, its number of
files and its last change (click a column header to sort by it). `Enter`
opens a folder, `Backspace` comes back; `Enter` on a file shows it in the
explorer. A right click on a row also copies its path.

Under the list, a map shows the same folder as nested rectangles, each one
as large as the room it takes: folders with their name and what they hold
(three levels deep), files coloured by kind (documents, images, videos,
audio, archives, text and code, programs). The row selected in the list is
outlined; a click on a rectangle selects its row, a double click opens a
folder or shows a file in the explorer, and the pointer resting on a
rectangle gives its path and size. Drag the line between the list and the
map to share the height.

Three buttons above the map (**Treemap**, **Wheel**, **Histograms**), or
`v` in turn, choose what shows the folder there. The wheel draws it in the
centre with what it holds in rings around it (four levels), each entry an
arc of its share; an entry and everything below it take one colour, files
are grey. A click on an arc selects its row, a double click opens a folder
or shows a file, a click in the centre goes back to the parent folder. The
histograms count the files of the folder and of everything below it by
size and by last change (side by side when there is room, else one over
the other), one bar for their number and one for the room
they take (the tooltip of a bar gives both); they follow the folder shown.

Beside the list, once the folder is read, its statistics: sizes (and the
room taken on the disk), files, folders, average file size, empty files
and folders, links, the oldest and newest change, the deepest folder; then
the room taken by kind of file (documents, images, videos, audio,
archives, text and code, programs), a histogram of the files by size
(empty, under 1k, 1k to 10k... 10G and more, k M G being powers of 1024:
one bar for their number, one for the room they take; the tooltip of a
group gives both), by last change (less than a day, a
week, a month, a year, 1 to 3 years, more) and by extension, the largest
files of the whole folder (a click shows one in the explorer), and the
entries that could not be read.

A click on a bar of a histogram (or `Enter` on the one with the focus), on
an age or on an extension of the statistics lists those files in the
[Deep Search](search.md#deep-search-shiftf) tab: the files below the folder
(the one shown for the histograms under the list, the folder read for the
statistics) of that size, that age or that extension, hidden ones included,
without the entries excluded from the calculation. The other criteria of
the form are cleared. Once the folder is read with a git filter (below),
the groups cannot be clicked: the Deep Search does not know that filter.

In a git repository, the statistics also give the room of its files
under the overview: the tracked files (those of the index), the untracked
ones that are not ignored, the ignored ones (what is left: build output,
dependencies, caches), the history (the `.git` folder, when the folder
read is the top of the repository) and the submodules and repositories
inside it, each with its share and its number of files. Then, after the
largest files, the largest ignored entries (the folders holding only
ignored files, and the ignored files beside the others) and the largest
tracked files; a click shows one in the explorer. For a folder inside a
repository, only what lies in that folder counts, and the top of the
repository is given.

A click on **Tracked** or **Untracked** counts only the repository files
(tracked and untracked, not ignored, with the submodules and nested
repositories whole; neither the history nor the ignored files), a click
on **Ignored** only the ignored ones (build output, dependencies, caches:
what can be cleaned). The folder is read again with those files; the
list, the map and the statistics hold only them, and the summary says
so. **Count All Files** in the statistics comes back; another folder
counts all its files again.

Symbolic links are not followed, a file with several hard links counts
once, and other disks mounted inside the folder are left out. The summary
under the title gives the room really taken on the disk too, and the
number of entries that could not be read. `Ctrl+W` or a middle click on
the tab closes it and stops the reading.
