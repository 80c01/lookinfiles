# Git

When the current folder is inside a git repository, LookinFiles shows what
changed, without running anything yourself. The `git` program is not
needed: LookinFiles reads the repository with libgit2.

LookinFiles shows the state of the repository; to stage, commit, push or
switch branches, use git in the [terminal](terminal.md). The display
updates by itself after those commands.

## In the explorer

Files show a coloured letter after their name:

| Badge | Meaning |
|---|---|
| **M** | Modified |
| **A** | Added to the index |
| **D** | Deleted |
| **R** | Renamed |
| **U** | Untracked (new file not yet added) |
| **!** | Merge conflict |

A folder shows **M** when it holds changed files, **U** when it only holds
new ones.

The bar at the bottom of the explorer shows the branch (⎇ `main`), with `*` when
the repository has uncommitted modifications, and `↑` / `↓` with commit counts
when ahead or behind its upstream tracking branch (e.g. `⎇ main * ↑1 ↓2`). The
preview of a folder lists the branch and the changed files.

## Change bars

In the preview of a text file and in editor tabs, a bar in the margin marks
the lines changed since the last commit, as in VS Code:

- green: added lines;
- blue: modified lines;
- red marker: deleted lines.

Editor tabs update the bars as you type. The minimap shows them along its
left edge.

## The Git tab

The **Git** tab, next to the **Preview** tab, appears when the current folder
is in a repository. The buttons at its top (or `v`) switch between its
five views: **Changes**, **History**, **Statistics**, **Repository** and
**Stashes & Tags**. It opens on **History**.

### Changes

What is not committed yet, in three groups:

- **Staged**: what the next commit will hold (`git add`);
- **Changes**: what changed in the files since then, not staged;
- **Untracked**: the new files git does not follow yet.

Each group is a row with an arrow: a click on it, `Enter` or `Left` /
`Right` fold and unfold it (`Left` on a file goes to its group); each group
stays as you left it when the list is read again. A file staged and then
changed again is in both of the first two groups.
Each file shows its status letter (the badges of the explorer), its folder
and the lines it adds and removes (`+12 −3`). Select a file to see its patch
below: what the commit will add for a staged file, what changed since it was
staged for the others, the whole file for an untracked one. `Enter` or a
double click previews the file. The button says how many changes there
are, from the other views too (counted from the status only, as fast as
`git status`); the list is read again each time the view is shown and when
the folder changes.

Below the list, the commit box. In the list, `s` stages the selected file
(a deleted one: its deletion), or every file of the selected group; `u`
unstages it, back to the last commit; `d` or `Delete` discards its changes
that are not staged, after a confirmation (the file goes back to what is
staged, else committed; untracked files are left alone). `c` goes to the
message: write it, then `Ctrl+Enter` (or **Commit**) commits what is staged,
with the name and email of your git configuration (`user.name`,
`user.email`). **Amend** replaces the last commit instead, its message
offered when the box is empty. `Esc` goes back to the list. The right click
on a file or a group offers the same actions. The list, the explorer badges
and the History are read again after each one; what went wrong (no
identity, a conflict left, nothing staged) shows under the message.

### History

The history, newest first, with the graph, commit, message (preceded by
coloured badges for `HEAD`, local and remote branches, and tags), author and
date of each commit (relative, in full in its tooltip). The graph draws each
commit as a dot on the line of its branch, every commit above its parents,
with a colour per line: a merge sends a line to the branch it brought in,
and lines meet where branches started. It is hidden while a filter is on,
since the commits left out would break its lines.

The list shows the commits of the current branch (`HEAD`). **All Branches**
(or `a` in the view) adds those of every local and remote branch and tag,
like `git log --all`: the graph then shows each branch beside the others. Select one to see its full
diff below, under a line giving its hash, subject, author and date. The
newest 100 commits are read first; scrolling to the end of the list (or
moving the selection to its last commit) reads the next 100.

**Git History** in the right-click menu of a file or folder of the explorer
shows only the commits that changed it (renames are not followed): its path
stands beside the filter field, and its cross brings every commit back.

The field above the list filters the history: only the commits whose
message, author (name or email) or hash hold every word typed (any case)
stay, searched through the whole history, not just the commits shown. Beside
it, how many commits are listed (the next ones that match are read in the
same way).
`Ctrl+F`, `/` in Vim mode or `C-s` in Emacs mode go to it from the list;
`Enter` or `Down` go back to the list, `Esc` empties it.

A right click on a commit copies its hash, its short hash or its whole
message. `Ctrl+C` (`y` in Vim mode, `M-w` in Emacs mode) copies the hash of
the selected commit.

The navigation keys of the global mode move in the list (`j` / `k` in Vim,
the arrows in every mode).

### Statistics

How many commits, by how many authors, from the first month to the last,
then:

- **The last twelve months**: a square per day, a column per week (Monday on
  top), darker with more commits;
- **By day of the week and hour**: a circle per hour of each day, larger
  with more commits, at the time of day of each author (in their own time
  zone);
- **By month**: a bar per month since the first commit (per year past six
  years);
- **Authors**: their commits, their share and the months of their first and
  last commits, most commits first (the first 20);
- **Languages**: the files of the last commit (`HEAD`) by language: a bar of
  each language's share of the lines, then for each language its files,
  lines, non-blank lines, size and share (the first 15, the others summed).
  The language comes from the file name or extension, or from the `#!` line
  of a script. Only the files git tracks are counted; binary files, files
  over 8 MiB, and generated or vendored ones (lock files such as
  `package-lock.json` or `Cargo.lock`, minified `.min.js` files, the folders
  `node_modules/`, `vendor/`, `third_party/`, `dist/`..., and the files marked
  `linguist-generated` or `linguist-vendored` in `.gitattributes`) are left
  out, and the summary says how many.

Each square, circle and bar gives its count in its tooltip. The whole
history is counted when the view is shown, and again after a commit; the
files, again only when the commit changed them.

### Repository

How the repository is set up:

- **Identity**: the name and email your commits are made with, and where
  each comes from (**System**, **Global**: your `~/.gitconfig`,
  **Repository**: its `.git/config`); **Not set** when missing; whether
  commits are signed, and with which key.
- **Remotes**: each remote and its URL (the push URL too when it differs).
- **Branches**: each local branch (the checked-out one in bold), its
  upstream and how many commits are to push (`↑`) or to pull (`↓`), **up to
  date**, **no upstream**, or **upstream gone** when its remote branch was
  deleted.
- **Configuration**: every setting with its level; a setting set again at
  a closer level is struck through (not in effect). The field above it
  filters the settings (name or value).

Passwords and tokens are never shown: in URLs (`https://me:•••@host/...`)
and in settings that hold them (tokens, passwords, extra HTTP headers).
The view only shows the setup; **Edit .git/config** and **Edit Global
Config** open those files in an editor tab. It is read again each time it
is shown.

### Stashes & Tags

Two groups, which fold like those of **Changes**:

- **Stashes**: what `git stash` put aside, newest first: its name
  (`stash@{0}`), its message (the branch and commit it was made on) and its
  age;
- **Tags**: each tag, newest first: its name, its message (else the subject
  of its commit), its commit and its date; its tooltip says whether it is
  annotated (`git tag -a`) or lightweight.

Select a stash to see below what it changes against the commit it was made
on (`git stash show --patch`), then the untracked files it holds when it
was made with `git stash -u`. Select a tag to see its tagger, date and
message when it is annotated, then its commit and the commit's diff (`git
show`). A right click copies the name, the hash or the message; `Ctrl+C`
(`y` in Vim mode, `M-w` in Emacs mode) copies the name. The view only
shows them: to apply, drop or make a stash or a tag, use git in the
terminal. It is read again each time it is shown.

## Diff and patch files

A `.diff` or `.patch` file is previewed with a summary of the files it
changes and coloured lines; `m` shows the raw text.
