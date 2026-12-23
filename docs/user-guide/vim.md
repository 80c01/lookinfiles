# Vim mode

Vim mode is a Vim engine with the real grammar, not a handful of
shortcuts: `["x][count]operator[count]motion`, text objects, registers,
marks, the dot repeat, macros, Visual block and Ex commands on ranges.

To use it everywhere, start with `lookinfiles -e vim` or pick **Vim** in the
status bar; the explorer and the preview then also move with `j` / `k`,
`gg` / `G`, `/`, `n` / `N`. To use it in one tab only, right-click the tab
title and pick **Vim**.

## The status line

At the bottom of the tab: the mode badge (NORMAL, INSERT, VISUAL...), the
keys typed so far, `recording @x` while a macro records, and the ruler.
`:`, `/` and `?` open the command line, with:

- history: `Up` / `Down`;
- completion of commands and `:set` options: `Tab` / `Shift+Tab` (all
  matches are listed, like Vim's wildmenu);
- `Ctrl+R x` inserts register `x`.

## What works

| Area | Supported |
|---|---|
| Operators | `d` `c` `y` `>` `<` `=` `g~` `gu` `gU` `g?` `gq` `gw` `gc`, doubled for lines (`dd`, `gUU`) |
| Comments | `gcc`, `gc` with a motion or on a selection: comment, or uncomment when all the lines are |
| Shell | `:%!sort`, `!ip` then a command, `!!` for the line: replace lines with the output of a command; `:!cmd` shows it. The window waits for the command, 10 seconds at most |
| Surround | `ysiw"` puts quotes around a word, `yss)` around the line, `cs'"` changes them, `ds(` removes them, `gS` acts on a selection; `t` is a tag (`ysiwtb` then `Enter`) |
| Motions | Words, line ends, `f` `t` `F` `T` `;` `,`, `%`, paragraphs, sentences, `H` `M` `L`, `[[` `]]`... |
| Going back | `g;` / `g,` to the last places changed, `gf` / `gF` to the file named under the cursor, `Ctrl+^` to the file edited before |
| In Insert mode | `Ctrl+R =` types the value of an expression (`6*7`, `strftime('%F')`), `Ctrl+X Ctrl+O` opens the completion list |
| Search offsets | `/pat/e` ends on the last character of the match (`d/pat/e` deletes it too), `/pat/+1` one line below; `n` keeps the offset |
| Text objects | `iw` `aw`, `is` `as`, `ip` `ap`, brackets, quotes, tags (`it` `at`), the next match of the search (`gn`: `cgn`, then `.` for each one) |
| Registers | `"a`–`"z` (`"A` appends), `"0`, `"1`–`"9`, `"-`, `"_`, `"+` / `"*` (system clipboard, also the default) |
| Visual | `v` `V` `Ctrl+V`, `gv`, `o`; `I` / `A` / `c` on every line of a block |
| Undo | `u` / `Ctrl+R`, one whole command per step |
| Marks and jumps | `m{a-z}`, `m{A-Z}` (across files), `` `a `` / `'a`, `Ctrl+O` / `Tab`, `:marks`, `:jumps` |
| Macros | `qa` … `q`, `@a`, `@@`, `@:` |
| Search | `/` `?` with Vim regular expressions, incremental, all matches highlighted with a `[n/total]` count; `*` `#`, `:noh` |
| Ex | `:s`, `:g` / `:v`, `:d`, `:y`, `:m`, `:t`, `:normal`, `:sort`, `:retab`, `:center`... on ranges (`%`, `'<,'>`, `/pat/`...) |
| Files and tabs | `:w[!]`, `:wq`, `:x`, `ZZ`, `:q!`, `:e[!]`, `:checktime`, `:saveas`, `gt` / `gT`, `:tabn` / `:tabp` |

`:%s/old/new/gc` asks about each match: `y` replaces it, `n` skips it, `a`
replaces it and all the next ones, `l` replaces it and stops, `q` or `Esc`
stops. `u` then undoes all of them at once.

`:w other.txt` writes a copy, the tab keeps its own file (`:saveas other.txt`
changes it); `:'<,'>w part.txt` writes the selected lines. An existing file is
only overwritten with `!` (`:w! other.txt`). `|` separates commands on a line:
`:%s/a/b/ | w`.

`:wa` saves every changed file of the workspace's editor tabs, `:qa` closes
these tabs (none if one has unsaved changes, `:qa!` drops them), `:wqa` does
both.

## Options

`:set` knows `ignorecase`, `smartcase`, `hlsearch`, `incsearch`,
`wrapscan`, `expandtab`, `autoindent`, `autoread`, `shiftwidth`, `tabstop`,
`softtabstop`, `textwidth`, `clipboard`, `scrolloff`, `number`,
`relativenumber` and `wrap`, with the `no` / `inv` / `!` / `?` / `+=` forms.

`:set textwidth=80` breaks the line at a blank while you type past the
column; in a source file only the comments are broken (their mark is
repeated). `gq` wraps lines already there (79 columns when it is 0, the
default).

As in Vim, the line break at the end of the file is not an extra empty
line, and `~` marks the screen lines below the last line. `fixendofline`
(`fixeol`, on by default) adds the break when writing a file that had none;
`:set nofixeol` keeps the file without it.

`:set` in a tab also counts for the files opened after it; the search
options, `clipboard` and `timeoutlen` change in every open file.
`:setlocal` is for this file only.

## Your vimrc

The first Vim tab reads `~/.config/lookinfiles/vimrc` (your `~/.vimrc` is
not read). It takes options, mappings and the `<leader>` key:

```vim
" a comment
set shiftwidth=2 number textwidth=80
let mapleader = " "
nnoremap <leader>w :w<CR>
nnoremap <leader>s :%s//g<Left><Left>
inoremap jk <Esc>
```

| Command | Keys are mapped |
|---|---|
| `:map` / `:noremap` | in Normal and Visual mode and after an operator |
| `:nmap` / `:nnoremap` | in Normal mode |
| `:vmap` / `:vnoremap` (`x`...) | in Visual mode |
| `:omap` / `:onoremap` | after an operator |
| `:imap` / `:inoremap` | in Insert mode |
| `:unmap`, `:nunmap`..., `:mapclear`, `:nmapclear`... | no longer |

The `nore` forms do not map their result again. `:nmap` alone lists the
mappings. A key that may start a mapping waits for the next one for
`timeoutlen` milliseconds (1000). `<Alt>` keys, function keys, `<expr>`,
`:cmap` and Vim scripts are not supported; the first line not understood is
shown when the tab opens, the others are still read. `:source` reads the file
again.

## Code navigation

`gd` or `Ctrl+]` goes to the definition, `gD` to the declaration, `K`
shows a help card, `gr` lists the references, `:Symbols` the symbols of
the file, `:TagbarToggle` (or `:Tagbar`) shows them beside the text, `:tag name` finds a name. `Ctrl+O` / `Tab` come back, first in
the file then across files. In files that are not code, `gd` keeps its Vim
meaning (first occurrence). See [code navigation](code-navigation.md).

## Window keys

`Ctrl+W w` / `Ctrl+W W` move the focus to the next / previous panel, and
`Ctrl+W c` closes the tab. Vim tabs keep `Ctrl+P` for Vim, so the file
finder is not available from them with that key: use it from the explorer
or the preview.

Every key is listed in the
[keyboard reference](../keyboard.md#editor-tabs) (Vim mode section).
