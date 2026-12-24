#!/bin/sh
# Full headless UI scenario: drives the application on a virtual X display.
#
# usage: tests/ui/run_ui_test.sh [BINARY]     (or: make ui-shots; the quick check is tests/ui/smoke.sh)
#
# Requires: Xvfb, xdotool, ImageMagick (sudo apt install xvfb xdotool imagemagick)
#
# Environment:
#   UI_OUT       output directory (default: build/ui); screenshots go to $UI_OUT/shots
#   UI_ICON_THEME  optional icon theme to force (e.g. hicolor, which has no
#                symbolic icons: checks that every icon falls back to one built
#                into GTK; a missing icon logs a warning and fails the test)
#   UI_LANGUAGE  interface language (default: en, untranslated)
#   UI_BASELINE  optional directory of reference screenshots (e.g. the shots of a
#                run on another branch); every step except the terminal and
#                animation ones must
#                match it within UI_TOLERANCE differing pixels (default: 50,
#                colors within 10% count as equal to absorb anti-aliasing noise)
#
# Fails when: the window does not open, a dialog opens a separate window, GTK
# logs a warning or critical, Ctrl+Q does not quit cleanly, or a screenshot
# differs from the baseline.
set -u

# English interface whatever the locale, so screenshots stay comparable
# (UI_LANGUAGE=fr runs the scenario with the French translation)
export LANGUAGE="${UI_LANGUAGE:-en}"

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
BIN=$(cd "$(dirname "${1:-$ROOT/lookinfiles}")" && pwd)/$(basename "${1:-lookinfiles}")
OUT=${UI_OUT:-$ROOT/build/ui}
case "$OUT" in /*) ;; *) OUT=$ROOT/$OUT ;; esac
TOLERANCE=${UI_TOLERANCE:-50}
SHOTS=$OUT/shots
# Fixed fixture path: the top bar shows it, so screenshots stay comparable
# between runs from different checkouts or output directories.
FIX=${TMPDIR:-/tmp}/lookin-ui

for tool in Xvfb xdotool import compare; do
    if ! command -v $tool >/dev/null 2>&1; then
        echo "ui-shots: '$tool' not found. Install: sudo apt install xvfb xdotool imagemagick"
        exit 1
    fi
done
[ -x "$BIN" ] || { echo "ui-shots: binary not found: $BIN (run make first)"; exit 1; }

rm -rf "$OUT" "$FIX"
mkdir -p "$SHOTS" "$FIX/home/.config/gtk-4.0" "$FIX/work/src" "$FIX/work/docs"

# --- Fixture: small git repository with one modified and several untracked files
# Fixed scrollbars: an overlay scrollbar shows for a moment after each scroll
# or resize, so whether a screenshot catches it would depend on timing
printf '[Settings]\ngtk-cursor-blink=false\ngtk-overlay-scrolling=false\n' > "$FIX/home/.config/gtk-4.0/settings.ini"
if [ -n "${UI_ICON_THEME:-}" ]; then
    printf 'gtk-icon-theme-name=%s\n' "$UI_ICON_THEME" >> "$FIX/home/.config/gtk-4.0/settings.ini"
fi
CFG="$FIX/home/.config/lookinfiles"
mkdir -p "$CFG/notes/General" "$CFG/notes/Projects and long notebook name"
# F7 runs the task without saving the edited tabs first: the quit step at the
# end checks the question about the unsaved ones
printf '[Tasks]\nsave-first=false\n' > "$CFG/settings.ini"
echo a > "$CFG/notes/General/short.txt"
echo c > "$CFG/notes/Projects and long notebook name/plan.md"
mkdir -p "$CFG/notes/General/Board.canvas"
{
    printf '<canvas version="1">\n'
    printf '  <text x="40" y="32" w="480"><span s="h">Board</span></text>\n'
    printf '  <text x="60" y="110" w="300">First <span s="b">idea</span>\nsecond line</text>\n'
    printf '</canvas>\n'
} > "$CFG/notes/General/Board.canvas/page.xml"
{
    printf '<?xml version="1.0" encoding="UTF-8"?>\n<bookmarks version="2">\n'
    printf '<folder name="Work folders" expanded="true">\n'
    printf '<bookmark name="Source directory of the project" target="%s/work/src"/>\n' "$FIX"
    printf '</folder>\n</bookmarks>\n'
} > "$CFG/bookmarks.xml"
mkdir -p "$FIX/home/.ssh"
printf 'Host demo-server\n    HostName 192.0.2.10\n    User demo\n' > "$FIX/home/.ssh/config"
(
    cd "$FIX/work" || exit 1
    printf '# Title\n\nSome *markdown* text.\n\n- item one\n- item two\n\n- [x] done task\n- [/] running task\n- [-] other running task\n- [ ] todo task\n' > README.md
    printf '#include <stdio.h>\nstatic int answer(void) {\n    return 42;\n}\nint main(void) {\n    printf("hi %%d\\n", answer());\n    return 0;\n}\n' > src/main.c
    printf '# Sources\n\nThe *entry point* is `main.c`.\n' > src/README.md   # folder preview README
    seq -f 'plain line %g' 1 1500 > notes.txt
    printf 'R&D <draft>\n' > 'R&D.txt'
    printf '* TODO Task one\n** Sub heading\nbody\n' > docs/plan.org
    # No extension: the preview detects the type from the content
    convert -size 160x90 gradient:'#3a7bd5-#00d2ff' png:docs/screenshot
    printf '#!/bin/sh\n# Greet the user\necho "hello $USER"\n' > docs/tool
    # ELF executable: architecture, type, linked libraries
    cp /bin/true docs/true
    # Unknown binary format: hex dump preview (all 256 byte values, twice)
    for i in $(seq 0 511); do printf "\\$(printf %03o $((i % 256)))"; done > docs/unknown.bin
    # Word document: headings, lists, table, image, link (tests/ui/fixtures)
    cp "$ROOT/tests/ui/fixtures/report.docx" docs/word-report.docx
    git init -q -b master . 2>/dev/null || git init -q .
    git add README.md notes.txt
    GIT_AUTHOR_DATE="2000-01-01T00:00:00Z" GIT_COMMITTER_DATE="2000-01-01T00:00:00Z" \
        git -c user.email=ui@test -c user.name=ui commit -qm init
    echo changed >> README.md
    # Change bars since the last commit: modified, added, deleted lines
    # (long file: the minimap shows them too)
    seq -f 'plain line %g' 1 1500 | sed -e '1s/1/one/' -e '2a added line' -e '50,59d' \
        -e '90,95s/$/ (edited)/' -e '$a added at the end' > notes.txt
    # One fixed date: the date sort and "N min ago" do not depend on how long
    # the steps take, only files changed by the scenario are newer
    find . -path ./.git -prune -o -exec touch -h -d '2000-01-01 00:00:00' {} +
) || { echo "ui-shots: fixture setup failed"; exit 1; }

# --- Virtual display (free display number chosen by Xvfb)
Xvfb -displayfd 3 -screen 0 1280x800x24 -nolisten tcp 3>"$OUT/display" 2>/dev/null &
XVFB=$!
i=0
while [ ! -s "$OUT/display" ] && [ $i -lt 50 ]; do sleep 0.1; i=$((i + 1)); done
[ -s "$OUT/display" ] || { echo "ui-shots: Xvfb did not start"; kill $XVFB 2>/dev/null; exit 1; }

export DISPLAY=":$(cat "$OUT/display")"
export GDK_BACKEND=x11 GSK_RENDERER=cairo NO_AT_BRIDGE=1
export HOME="$FIX/home" XDG_CONFIG_HOME="$FIX/home/.config"
# The top bar CPU chart reads nothing: screenshots stay comparable
export LOOKIN_SYSMON_FROZEN=1
export LOOKIN_CLOCK_FROZEN=1
export LOOKIN_UI_PROBE="$OUT/probe"
PROBE=$LOOKIN_UI_PROBE

APP=
cleanup() {
    [ -n "$APP" ] && kill "$APP" 2>/dev/null
    kill $XVFB 2>/dev/null
}
trap cleanup EXIT INT TERM

cd "$FIX/work" || exit 1
"$BIN" -s 1280x800 "$FIX/work" > "$OUT/app.log" 2>&1 &
APP=$!

WIN=
i=0
while [ -z "$WIN" ] && [ $i -lt 50 ]; do
    sleep 0.2
    WIN=$(xdotool search --pid $APP 2>/dev/null | tail -1)
    i=$((i + 1))
done
[ -n "$WIN" ] || { echo "ui-shots: FAIL - application window did not open"; cat "$OUT/app.log"; exit 1; }
sleep 2
xdotool windowfocus --sync "$WIN" 2>/dev/null

# --- Scenario: one screenshot per step, named NN_<step>.png
n=0
# Screen hash, to see when it stops changing
screen_hash() { import -window root rgb:- | md5sum; }
# Wait until the application has handled everything queued (LOOKIN_UI_PROBE:
# it writes a new number to $PROBE once idle after SIGUSR2), at most 3 s.
# Not SIGUSR1: WebKit takes it once a browser tab loads, and crashes on it.
# An application gone (crashed) is recorded in $died: the first step without it.
died=
app_idle() {
    before=$(cat "$PROBE" 2>/dev/null)
    kill -USR2 "$APP" 2>/dev/null || { died=${died:-$n}; return; }
    j=0
    while [ "$(cat "$PROBE" 2>/dev/null)" = "$before" ] && [ $j -lt 300 ]; do
        sleep 0.01
        j=$((j + 1))
    done
}
# Shoot once the application is idle and the screen still (background work,
# such as a preview read in a thread, ends with a redraw: at most about 1 s)
shot() {
    n=$((n + 1))
    sleep 0.05
    app_idle
    prev=$(screen_hash)
    i=0
    while [ $i -lt 20 ]; do
        sleep 0.05
        app_idle
        cur=$(screen_hash)
        [ "$cur" = "$prev" ] && break
        prev=$cur
        i=$((i + 1))
    done
    import -window root "$SHOTS/$(printf %02d $n)_$1.png"
    [ -z "${UI_LABELS:-}" ] || cp "$PROBE.labels" "$SHOTS/$(printf %02d $n)_$1.txt"
}
key() { xdotool key --delay 120 "$@"; }
# A text shown (LOOKIN_UI_PROBE writes them all, with their places): "x y" of
# its middle in $at. PLACE: bar (the top bar), tab, row (the explorer), page
# (right of the explorer, below the tabs), editor (the rightmost there), any.
# "Text*": what starts so, "*text*": what has it; WORD: the middle of this
# word of it. A text not shown within 2 s fails the test: the steps after it
# would test nothing.
missing=
find_text() {
    at=
    k=0
    while [ -z "$at" ] && [ $k -lt 20 ]; do
        app_idle
        at=$(awk -v t="$1" -v place="${2:-any}" -v word="${3:-}" '
            { x = $1 + $3 / 2; y = $2 + $4 / 2; text = $0; sub(/^([^ ]+ ){4}/, "", text) }
            place == "tab" { sub(/ +•$/, "", text) }   # a modified file
            place == "bar" && y > 34 { next }
            place == "tab" && (y < 36 || y > 64) { next }
            place == "row" && (x > 250 || y < 66) { next }
            (place == "page" || place == "editor") && (x < 250 || y < 66) { next }
            text == t || (t ~ /^\*.*\*$/ && index(text, substr(t, 2, length(t) - 2))) ||
            (t ~ /\*$/ && index(text, substr(t, 1, length(t) - 1)) == 1) {
                if (word != "")   # the letters of a code line are all as wide
                    x = $1 + $3 * (index(text, word) - 1 + length(word) / 2) / length(text)
                if (!found || x > at_x) { at_x = x; at_y = y }
                found = 1
                if (place != "editor") exit
            }
            END { if (found) printf "%d %d", at_x, at_y }' "$PROBE.labels" 2>/dev/null)
        [ -n "$at" ] || sleep 0.1
        k=$((k + 1))
    done
    [ -n "$at" ] || missing="$missing
  after step $n: \"$1\" (${2:-any})"
}
# click TEXT [PLACE] [BUTTON]
click() {
    find_text "$1" "${2:-any}"
    # shellcheck disable=SC2086 # x and y
    [ -z "$at" ] || xdotool mousemove $at click "${3:-1}"
}
# point_at WORD LINE PLACE: the pointer on a word of a line of text
point_at() {
    find_text "$2" "$3" "$1"
    # shellcheck disable=SC2086 # x and y
    [ -z "$at" ] || xdotool mousemove $at
}
# The text is there: the step before did what it should
expect() { find_text "$@"; }
# Drag with the left button from (x1, y1) to (x2, y2) in small steps; with a
# name, shoot while the button is still held
drag() {
    xdotool mousemove "$1" "$2" mousedown 1
    sleep 0.2
    i=1
    while [ $i -le 10 ]; do
        xdotool mousemove $(($1 + ($3 - $1) * i / 10)) $(($2 + ($4 - $2) * i / 10))
        sleep 0.05
        i=$((i + 1))
    done
    xdotool mousemove $(($3 + 1)) "$4"
    [ -n "${5:-}" ] && shot "$5"
    xdotool mouseup 1
}

shot start
key Down Down;          shot select_readme_md
key Down;               shot preview_readme_md_tasks
key alt+Right                                       # focus the preview
key o; sleep 0.5;       shot preview_tagbar_shown   # headings of the rendered README.md
key q;                  shot preview_tagbar_hidden
key alt+Left
key Home;               shot gg_first_row
key Home;               shot gg_reselect_same_row
key Down;               shot dir_preview_readme   # src: table, git line, rendered README.md
key Up
key space;              shot expand_docs
key Down;               shot select_plan_org
xdotool mousemove 390 88 click 1
                        shot org_todo_clicked
key alt+Left;           shot explorer_focused
key Return;             shot open_org_in_editor
xdotool mousemove 600 79 click 1     # cursor on the first heading
key shift+Right;        shot org_editor_todo_cycled
# Org editing: heading folding, global visibility, structure editing, tables
key Tab;                shot org_editor_children   # opened folded (#+STARTUP: overview)
key Tab;                shot org_editor_subtree
key Tab;                shot org_editor_folded
key Tab
key shift+Tab;          shot org_editor_contents   # global cycle from the startup overview
key shift+Tab;          shot org_editor_show_all
key alt+Return
xdotool type --delay 80 "Second"
                        shot org_editor_new_heading
key alt+Up;             shot org_editor_subtree_moved_up
xdotool keydown ctrl key --delay 120 c t keyup ctrl
                        shot org_editor_ctrl_c_ctrl_t
key End Return
xdotool type --delay 60 "|name|qty|"
key Tab
xdotool type --delay 60 "apple"
key Tab
xdotool type --delay 60 "12"
key Tab;                shot org_editor_table_aligned
# Minibuffer: Tab completes M-x command names, Escape quits
key alt+x
xdotool type --delay 60 "org-cl"
key Tab;                shot minibuffer_tab_completion
key Escape;             shot minibuffer_quit
# Incremental search: extends in place, fails, wraps, DEL undoes, C-g goes back
key ctrl+s
xdotool type --delay 80 "ap"
                        shot isearch_typed
key ctrl+s;             shot isearch_failing
key ctrl+s;             shot isearch_wrapped
key BackSpace BackSpace; shot isearch_backspace
key ctrl+g;             shot isearch_failing_part_dropped
key ctrl+g;             shot isearch_cancelled   # back where the search started
key ctrl+s
xdotool type --delay 80 "task"
key Return;             shot isearch_accepted
# C-SPC sets the mark, then C-f / C-n extend the region; C-g drops it
key alt+less            # M-<: beginning of buffer
xdotool keydown ctrl key --delay 120 space f f f f f n keyup ctrl
                        shot emacs_region
key ctrl+g;             shot emacs_region_cleared
# C-SPC C-SPC sets then deactivates the mark
xdotool keydown ctrl key --delay 120 space space f keyup ctrl
                        shot emacs_mark_deactivated
key ctrl+alt+s
xdotool type --delay 80 "ta.k"
                        shot emacs_regexp_isearch
key ctrl+g
key ctrl+x space
key ctrl+n ctrl+n ctrl+f ctrl+f ctrl+f
                        shot emacs_rectangle_selected
key ctrl+g
key ctrl+u 3 asterisk;  shot emacs_argument           # three stars typed
key ctrl+slash
key F3 minus F4 F4;     shot emacs_macro_played       # "-" recorded, then played
key ctrl+slash          # both, typed one after the other
# C-u C-c . inserts a timestamp with the current time (undone afterwards)
key End
xdotool keydown ctrl key --delay 120 u c keyup ctrl
key period;             shot org_timestamp_time_prompt
key Return;             shot org_timestamp_with_time
key ctrl+slash
# M-x text-mode: plain Emacs editing of the .org file (unfolded, modeline Text);
# M-x org-mode: back to Org-mode, folded as at startup
key alt+x; xdotool type --delay 60 "text-mode"; key Return
                        shot emacs_text_mode
key Tab;                shot text_mode_tab_no_fold
key ctrl+slash          # undo the Tab
key alt+x; xdotool type --delay 60 "org-mode"; key Return
                        shot emacs_org_mode
# Org files open in Emacs mode: C-x C-s with Ctrl held down
xdotool keydown ctrl key --delay 120 x s keyup ctrl
                        shot org_editor_saved
click plan.org row                   # plan.org row: focus the explorer (M-Left is an Emacs key)
                        shot explorer_focused_again
key Down;               shot detect_image_without_extension
key Down;               shot detect_script_without_extension
key Down;               shot elf_summary
key m;                  shot elf_raw_hex_dump
key m
key Down;               shot hex_dump_unknown_binary
key Down;               shot word_document
key m;                  shot word_document_raw_hex_dump
key m
key Up Up Up Up Up      # back to plan.org
key question;           shot help_open
key ctrl+f; xdotool type --delay 60 "bookmark"
sleep 0.3;              shot help_filtered          # only the bookmark shortcuts
key Escape;             shot help_filter_left       # back to the list, filter kept
key question;           shot help_closed
key F1;                 shot help_guide_tab        # user guide in the Help tab
key Tab;                shot help_guide_link_selected
key Return;             shot help_guide_link_followed  # the first link of the contents
key shift+h;            shot help_guide_back
key Page_Down;          shot help_guide_scrolled
key ctrl+f; xdotool type --delay 60 "minimap"
key Return;             shot help_guide_search_results  # the sections that hold the word
key Tab Return;         shot help_guide_search_opened   # the first result, the word highlighted
key F3;                 shot help_guide_search_next     # the next highlighted word
key shift+h;            shot help_guide_search_back     # back to the results
key ctrl+w;             shot help_guide_closed
key ctrl+shift+b; sleep 1; shot browser_tab_empty    # address bar focused (or a notice without WebKit)
key ctrl+w;             shot browser_tab_closed
key shift+s; sleep 1;   shot disk_usage_tab        # the folder of plan.org, read in the background
key v;                  shot disk_usage_wheel      # the wheel under the list
key v;                  shot disk_usage_histograms # the files of the folder by size and age
key v;                  shot disk_usage_treemap    # back to the treemap
key ctrl+w;             shot disk_usage_closed
key shift+f;            shot deep_search_tab       # the folder of plan.org, the name field focused
# The folder: work/, whose subfolders (docs, src) Ctrl+Space suggests (docs
# has none: no list would open, and Escape would then leave the tab)
key shift+Tab shift+Tab ctrl+a; xdotool type --delay 40 "/tmp/lookin-ui/work/"
key ctrl+space;         shot deep_search_folder_suggest # Ctrl+Space in the folder: folders suggested
key Escape                                         # suggestions hidden
xdotool mousemove 500 166 click 1                  # the name field
xdotool type --delay 60 "plan"
key Return; sleep 1;    shot deep_search_results   # the entries named *plan*, found in the background
key Down;               shot deep_search_list      # the first result selected
key space;              shot deep_search_space_front # Space: the Preview tab in front, focused
key Escape;             shot deep_search_escape_back # Escape in the preview: back to the results
key Tab Right Return;   shot deep_search_chart_bar # the size chart focused, the files under 1k listed alone
key ctrl+alt+Right; sleep 1; shot deep_search_beside_preview # in the editor panel, its result previewed beside it
key space;              shot deep_search_space_preview # Space previews the result selected
key ctrl+w;             shot deep_search_closed
click plan.org row                   # plan.org row: the explorer focused again
key End;                shot G_last_row
key Up;                 shot select_previous_row
key Down Down;          shot select_next_rows
key Return;             shot open_editor_notepad
xdotool mousemove 1220 600 click --repeat 3 --delay 150 5   # wheel down over the minimap
                        shot minimap_wheel_scrolled
xdotool click --repeat 3 --delay 150 4                       # and back up
click notes.txt tab 3;  shot tab_mode_menu   # the tab's mode is marked
key Escape
xdotool mousemove 700 300 click 1    # focus the editor text
xdotool type --delay 80 "Edited "
                        shot editor_modified
key ctrl+s;             shot editor_saved
key ctrl+alt+n;         shot editor_line_numbers
key ctrl+alt+n;         shot editor_line_numbers_hidden
key ctrl+f; xdotool type --delay 60 "e"
                        shot editor_notepad_find_typed   # every match highlighted
key F3;                 shot editor_notepad_find_next
key shift+F3;           shot editor_notepad_find_prev
key Escape;             shot editor_notepad_find_closed  # the match stays selected
key ctrl+g; xdotool type --delay 60 "2"
                        shot editor_notepad_goto_bar
key Return;             shot editor_notepad_goto_line
click notes.txt tab 3                # tab menu: the only way to change a tab's mode
click Vim page
expect NORMAL
key Escape g g l v l l l j; shot vim_visual
expect VISUAL
key V;                  shot vim_visual_line
key Escape;             shot vim_visual_cancelled
# Vim engine: block selection, pending operator, recording, Ex substitute,
# incremental search, then undo back to the saved text (no [+])
key ctrl+v j l;         shot vim_visual_block
key Escape 2 d;         shot vim_operator_pending
key Escape q a;         shot vim_recording
key q
key colon w Tab;        shot vim_wildmenu          # every match listed, first one inserted
key Tab Tab;            shot vim_wildmenu_cycled
key ctrl+u Escape
key colon
xdotool type --delay 60 "%s/added/ADDED/"
                        shot vim_cmdline
key Return;             shot vim_substituted
key slash
xdotool type --delay 60 "line 12"
                        shot vim_incsearch
key Return;             shot vim_search_highlight
key u;                  shot vim_undone
expect "1 change*"
key y s i w parenright; shot vim_surrounded
key u
key colon; xdotool type --delay 60 "set rnu"
key Return;             shot vim_relative_numbers
key colon; xdotool type --delay 60 "set nornu"
key Return
click Preview tab;      shot preview_default_mode   # bar: global mode Notepad
click notes.txt tab                  # back to the Vim tab (notes.txt)
xdotool mousemove 700 300 click 1;  shot vim_tab_mode_again     # bar: still Notepad
click notes.txt tab 3;  shot tab_mode_menu_vim      # Vim marked
key Escape
xdotool mousemove 700 300 click 1    # focus the Vim tab text
key ctrl+w c;           shot editor_closed   # Vim window command closes the tab
xdotool mousemove 150 600 click 1    # focus the explorer (empty area)
key ctrl+w;             shot last_editor_closed   # must show Preview, not Git
key alt+plus;           shot workspace_added
key alt+1;              shot workspace_1
key i;                  shot hidden_toggle
key o;                  shot sort_cycle
# Cycling views must not leave names ellipsized (cached cell widths)
key ctrl+a;             shot bookmarks_view
key Down;               shot bookmark_dir_preview   # folder preview once its kind is read
key ctrl+a;             shot files_after_bookmarks
key ctrl+u;             shot notes_view
# Canvas note: Enter opens the Canvas tab; Ctrl+Enter adds a text box, Esc
# selects it, the arrows move it, Delete removes it, Ctrl+Z brings it back,
# Ctrl+Shift+Z deletes it again, Ctrl+W closes the tab
key ctrl+f; xdotool type --delay 60 "Board"; key Escape
                        shot canvas_preview_summary
key Return;             shot canvas_open
key ctrl+Return; xdotool type --delay 60 "Hello canvas"
key ctrl+a ctrl+b;      shot canvas_text_bold
key End Return; xdotool type --delay 60 -- "- [ ] task"  # --: the text starts with a dash
key ctrl+space;         shot canvas_checkbox_toggled
key Escape;             shot canvas_block_selected
key Right Right shift+Down;  shot canvas_block_moved
key Delete;             shot canvas_block_deleted
key ctrl+z;             shot canvas_undo_delete
key ctrl+shift+z;       shot canvas_redo_delete
# Drawing tools: R and a drag draw a rectangle (selected, its style in the
# panel), P and a drag a pencil stroke, Esc goes back to Select
key r;                  shot canvas_tool_rectangle
drag 700 400 900 520;   shot canvas_rect_drawn
key p; drag 600 600 640 660; drag 640 660 800 640
                        shot canvas_pencil_drawn
key Escape;             shot canvas_tool_select
# Multi-selection: a drag on the empty page around both shapes selects them,
# the arrows move them together, Shift+click takes the rectangle out, Ctrl+Z
# undoes the move
drag 560 360 960 700 canvas_band_drawn
                        shot canvas_band_selected
key Right Right;        shot canvas_group_moved
xdotool keydown shift mousemove 820 460 click 1 keyup shift
                        shot canvas_shift_click
key ctrl+z;             shot canvas_group_undo
# Groups: the band selects both shapes again and Ctrl+G groups them; after
# Esc, a click on the rectangle selects the whole group; Ctrl+Shift+G
# ungroups them
drag 560 360 960 700;   key ctrl+g; shot canvas_grouped
key Escape; xdotool mousemove 820 460 click 1
                        shot canvas_group_click
key ctrl+shift+g;       shot canvas_ungrouped
# Bound arrow: O draws an ellipse, A an arrow from the rectangle to it; the
# ellipse selected and moved down, the arrow end follows it
key o; drag 1000 400 1150 500
key a; drag 880 460 1010 450;  shot canvas_arrow_bound
xdotool mousemove 1075 450 click 1
key shift+Down shift+Down;     shot canvas_arrow_follows
# Text in shapes: Enter on the selected ellipse types in it, a double click
# on the rectangle too; Esc selects the shape again
key Return; xdotool type --delay 60 "Goal"; key Escape
                        shot canvas_shape_text_enter
xdotool mousemove 780 450 click --repeat 2 --delay 80 1
xdotool type --delay 60 "Start"; key Escape
                        shot canvas_shape_text_double_click
# Ctrl+D duplicates the selected rectangle; Ctrl+C then Ctrl+V pastes it at
# the pointer
key ctrl+d;             shot canvas_duplicate
key ctrl+c; xdotool mousemove 1100 640; key ctrl+v
                        shot canvas_paste
# Ctrl+Shift+[ sends the pasted rectangle behind the others
key ctrl+shift+bracketleft;  shot canvas_send_to_back
# Ctrl+Shift+K locks it: the arrows and Delete leave it in place
key ctrl+shift+k Right Delete;  shot canvas_locked
key ctrl+shift+k;       shot canvas_unlocked
# Ctrl+A selects every block; Esc deselects
key ctrl+a;             shot canvas_select_all
key Escape
# Line points: L draws a line (selected), a drag of its middle adds a point
# (active, filled), Delete removes that point, not the line
key l; drag 640 720 840 720
drag 740 720 740 680;   shot canvas_line_point_added
key Delete;             shot canvas_line_point_removed
# Zoom: Ctrl+= zooms in (the header shows the scale), Ctrl+0 back to 100 %
key ctrl+equal ctrl+equal;  shot canvas_zoom_in
key ctrl+0;             shot canvas_zoom_reset
key ctrl+w;             shot canvas_closed
key ctrl+u;             shot files_after_notes
key ctrl+shift+r;       shot remote_view
key shift+a;            shot remote_new_folder_dialog
key Escape;             shot remote_new_folder_closed
key ctrl+shift+r;       shot files_view_back
# Dialogs are drawn inside the main window, never in a window of their own
key a;                  shot new_file_dialog
windows=$(xdotool search --onlyvisible --pid $APP 2>/dev/null | wc -l)
key Escape;             shot new_file_dialog_closed
# Rename, then u: the status bar offers Undo, and u renames it back
key r; xdotool type --delay 60 "renamed-entry"; key Return
                        shot rename_notice_undo
key u;                  shot rename_undone
key e;                  shot files_open_in_editor
click plan.org row 3;  shot files_context_menu
key Escape;             shot files_context_menu_closed
key ctrl+p; xdotool type --delay 60 "plan"
                        shot quick_open_filtered
key Escape;             shot quick_open_closed
# Ctrl+Alt+O from the explorer: symbols of the project of its folder
key ctrl+alt+o; xdotool type --delay 60 "main"
                        shot workspace_symbols_explorer
# Alt+K: only the functions; Alt+Shift+K: every kind again
key alt+k;              shot workspace_symbols_functions
key alt+shift+k;        shot workspace_symbols_all_kinds
key Escape;             shot workspace_symbols_explorer_closed
# Search in files options: an invalid regex disables Search; letters in
# order greys out whole word; files to include / exclude, ignored files;
# cancelled, the options are left as they were
key ctrl+shift+f; xdotool type --delay 60 "TOD("; key alt+r
                        shot search_in_files_regex_error
key alt+m alt+w alt+l;  shot search_in_files_options
key alt+n; xdotool type --delay 60 "*.md, src/"
key alt+x; xdotool type --delay 60 "tests/"; key alt+i
                        shot search_in_files_filters
key alt+l alt+w alt+m Escape
                        shot search_in_files_cancelled
key ctrl+shift+f; xdotool type --delay 60 "TODO"; key Return
sleep 2;                shot search_in_files_results
key alt+Left;           shot explorer_after_search
key alt+Up;             shot parent_folder
key H;                  shot folder_history_back
key L;                  shot folder_history_forward
key H
key alt+r;              shot recent_places
key Escape;             shot recent_places_closed
key alt+l;              shot layout_switcher      # current panels, then the default layout
key Down;               shot layout_switcher_preview_default
key alt+l;              shot layout_switcher_next # Alt+L again: the next layout (a built-in preset)
key Down Escape;        shot layout_switcher_restored
key alt+l Tab Return;   shot layouts_dialog       # Edit Layouts…: the default and the built-in presets
key Escape;             shot layouts_dialog_closed
# Layout history (Alt+Shift+Left / Alt+Shift+Right): step back and forward
key ctrl+shift+l;       shot layout_history_changed
key alt+shift+Left;     shot layout_history_back
key alt+shift+Right;    shot layout_history_forward
key alt+shift+Left
# Themes (Alt+T, Preferences on Appearance): selecting a row previews it, Escape goes back, Enter applies
key alt+t;              shot themes_dialog
key Down;               shot themes_light_preview
key Escape;             shot themes_cancelled          # Dark Modern again
key alt+t; key Down Down Return; shot themes_high_contrast_applied
key alt+t; key Home Return;      shot themes_dark_again
# Preferences (Ctrl+,): the section shown last (Appearance), Escape cancels
key ctrl+comma;                  shot preferences_dialog
key Escape;                      shot preferences_closed
# Ctrl+= / Ctrl+0: larger fonts, then the theme's sizes
key ctrl+equal ctrl+equal;       shot fonts_larger
key ctrl+0;                      shot fonts_theme_sizes
echo "external" > "$FIX/work/external.txt"   # created outside the app: the tree must update
sleep 3;                shot external_file_created   # let the async rescan settle
click Git tab                        # Git tab, on its History view
sleep 1;                shot git_history_view
click "Changes (*" page
sleep 1;                shot git_changes_view      # external.txt untracked, its patch below
click "Changes (2)" page             # the first group's row: folded
sleep 0.3;              shot git_changes_group_folded
click "Changes (2)" page             # and unfolded
sleep 0.3;              shot git_changes_group_unfolded
click README.md page                 # its first file; Left: its group, Left: folded
key Left Left;          shot git_changes_folded_by_key
key Right;              shot git_changes_unfolded_by_key
key Down; key s; sleep 1; shot git_changes_staged     # s: README.md staged
key u; sleep 1;         shot git_changes_unstaged      # u: and unstaged
click History page                   # History button again
# Commit made outside the app: the Git tab must list it (fixed date: stable shot)
( cd "$FIX/work" && git add external.txt &&
  GIT_AUTHOR_DATE="2000-01-02T00:00:00Z" GIT_COMMITTER_DATE="2000-01-02T00:00:00Z" \
      git -c user.email=ui@test -c user.name=ui commit -qm "external commit" )
sleep 3;                shot git_tab_after_commit
key a; sleep 1;         shot git_all_branches      # every branch and tag: the button on
key a; sleep 1;         shot git_head_only         # back to the current branch
click init page                     # older commit: its diff replaces the newest one
                        shot git_older_commit
# Filter the history (Ctrl+F from the list): only "external commit" stays;
# Enter goes back to the list with the filter kept, Escape twice empties it
key ctrl+f; xdotool type --delay 60 "external"
sleep 0.5;              shot git_filter_typed
key Return;             shot git_filter_back_to_list
key ctrl+f Escape;      shot git_filter_emptied
key Escape;             shot git_filter_closed
key ctrl+c;             shot git_copy_hash         # notice with the full hash
click "external commit" page 3; sleep 0.3; shot git_commit_menu
key Escape;             shot git_commit_menu_closed
# A longer history: the first page lists 100 commits, End reads the rest
( cd "$FIX/work" && i=0 && while [ $i -lt 150 ]; do
      d=$(printf '2000-01-03T%02d:%02d:00Z' $((i / 60)) $((i % 60)))
      GIT_AUTHOR_DATE=$d GIT_COMMITTER_DATE=$d \
          git -c user.email=ui@test -c user.name=ui commit -q --allow-empty -m "filler $i"
      i=$((i + 1))
  done )
sleep 3;                shot git_first_page
key End;                shot git_next_page         # 152 commits listed, the 100th selected
key v; sleep 1;         shot git_statistics_view   # v again: commits by day, hour, month, author
key v; sleep 1;         shot git_repository_view   # identity, remotes, branches, configuration
# A tag and a stash made outside the app (fixed dates: stable shot)
( cd "$FIX/work" && export GIT_AUTHOR_DATE="2000-01-04T00:00:00Z" GIT_COMMITTER_DATE="2000-01-04T00:00:00Z" &&
  git -c user.email=ui@test -c user.name=ui tag -a v1.0 -m "First release" &&
  echo "draft" >> README.md &&
  git -c user.email=ui@test -c user.name=ui stash push -q -m "try a draft" )
key v; sleep 1;         shot git_stash_tags_view   # the stash, its patch below, then the tag
key Down Down;          shot git_tag_selected      # the tag: its message, then its commit
key ctrl+c;             shot git_copy_tag_name     # notice with "v1.0"
key v v;                shot git_history_again     # Changes, then History
# Editor tabs dragged with the mouse: an edge of an editor splits it, its tab
# bar takes the tab (the emptied split closes)
click plan.org tab
key ctrl+alt+Right;     shot tab_docked   # plan.org to the editor panel
click README.md row; key Return;  shot second_editor_tab   # README.md, beside plan.org
# (a text not found has no place: 0 0, already told)
find_text README.md tab;   from=${at:-0 0}
drag ${from% *} ${from#* } 1000 700 tab_drag_bottom_edge
                        shot tab_dropped_split_down
find_text README.md editor; from=${at:-0 0}
find_text plan.org tab;    to=${at:-0 0}
drag ${from% *} ${from#* } ${to% *} ${to#* } tab_drag_tab_bar
                        shot tab_dropped_back
# Each workspace keeps its own editor splits: workspace 3 moves tabs between
# notebooks without touching (or closing) the splits of workspace 1
key ctrl+alt+Down;      shot ws1_editor_split
key alt+plus;           shot ws3_added
key End Return ctrl+alt+Right; shot ws3_editor_dedicated
# The explorer can be hidden while the dedicated editor is the only other panel
click Preview bar                    # Preview pill: hide the preview
click Explorer bar;     shot ws3_editor_alone   # Explorer pill: hide it
click Explorer bar                   # show the explorer again
click Preview bar                    # and the preview
xdotool mousemove 1000 400 click 1; key ctrl+Home; shot ws3_editor_panels_restored
key alt+Left alt+Left Up Return ctrl+alt+Down; shot ws3_editor_split
key ctrl+alt+Up;        shot ws3_editor_unsplit
key alt+1;              shot ws1_editor_split_kept
key alt+3;              shot ws3_editors_kept
key alt+minus;          shot ws3_removed
# Code navigation (docs/code-nav.md): src/main.c calls answer() on line 6
click src row; key space
click main.c row;       shot code_nav_preview_main_c
point_at answer "*printf*" page
xdotool keydown ctrl click 1 keyup ctrl
sleep 1;                shot code_nav_preview_ctrl_click   # editor opened on "static int answer"
expect "Definition of answer*"
key ctrl+alt+minus;     shot code_nav_back            # back to the call (Notepad)
point_at answer "*printf*" editor
xdotool keydown ctrl click 1 keyup ctrl
sleep 0.5;              shot code_nav_ctrl_click      # Ctrl+Click in the editor
key ctrl+alt+minus
key ctrl+k ctrl+i; sleep 1; shot code_help_card       # what answer() is
key Escape End Left Left Left
key ctrl+shift+space; sleep 1; shot code_help_signature   # inside answer( )
key Escape Left
key shift+F12; sleep 1; shot code_refs_tab            # References tab after Git
key Return; sleep 0.5;  shot code_refs_opened         # first reference opened
key ctrl+shift+F12; sleep 0.5; shot code_implementations # Ctrl+Shift+F12: implementations, or why not (no server)
key ctrl+shift+o; sleep 0.5; shot code_symbols_dialog
xdotool type --delay 80 "ma"
                        shot code_symbols_filtered
key alt+k;              shot code_symbols_functions   # only the functions, counts in the drop-down
key alt+shift+k;        shot code_symbols_all_kinds
key Return; sleep 0.5;  shot code_symbols_jumped      # cursor on main()
key shift+alt+f; sleep 0.5; shot code_format          # Shift+Alt+F: formatted, or why not (no server)
key ctrl+period; sleep 0.5; shot code_actions         # Ctrl+.: the code actions, or why not
key Escape
key ctrl+slash;         shot lines_commented          # Ctrl+/: main() commented
key ctrl+slash;         shot lines_uncommented        # and back
key alt+Down;           shot line_moved_down          # Alt+Down: the line below main()'s
key alt+Up;             shot line_moved_up
key shift+alt+Down;     shot line_copied_down         # a copy below, the cursor on it
key ctrl+shift+k;       shot line_deleted             # the copy deleted
key ctrl+shift+p; sleep 0.5; shot command_palette     # every command, with its keys
xdotool type --delay 60 "fmt"
                        shot command_palette_filtered # Format Document, Format Selection first
key Escape;             shot command_palette_closed
key F9;                 shot breakpoint_set           # a red dot left of the line numbers
key F5; sleep 1;        shot debug_program_dialog     # the program of the C project asked
key Escape; sleep 0.3;  shot debug_dialog_cancelled
key F9;                 shot breakpoint_removed
key Up                                           # from its "}" into main()
key ctrl+shift+bracketleft; shot fold_closed     # Ctrl+Shift+[: main() folded, a right arrow in the gutter
key ctrl+shift+bracketright; shot fold_opened
key ctrl+k ctrl+0;      shot fold_everything      # Ctrl+K Ctrl+0: every block folded
key ctrl+k ctrl+j;      shot fold_nothing
key shift+alt+Right shift+alt+Right; shot selection_expanded # Shift+Alt+Right twice: the word, then around it
key shift+alt+Left;     shot selection_shrunk
key Left;               shot selection_dropped
key ctrl+k ctrl+o; sleep 1; shot tagbar_shown       # symbols beside the text, on main()
key c;                  shot tagbar_collapsed     # every group collapsed
key c;                  shot tagbar_expanded
key s;                  shot tagbar_by_line
key s Up Return; sleep 0.5; shot tagbar_jumped        # cursor on answer()
expect "Ln 2,*"
key alt+Right;          shot tagbar_alt_focused   # Alt+Right: from the text into the tagbar
key ctrl+f; xdotool type --delay 60 "ans"
                        shot tagbar_search        # Ctrl+F in the tagbar: answer() selected
key Escape;             shot tagbar_search_done   # bar closed on the match
key ctrl+End;           shot tagbar_moved_last    # last row
key alt+Left;           shot tagbar_alt_back      # Alt+Left: back in the text
key ctrl+k ctrl+o;      shot tagbar_hidden
click main.c tab 3
click Vim page                       # in the tab menu
expect NORMAL
key slash; xdotool type --delay 60 "answer"; key Return
key g d; sleep 0.5;     shot code_nav_vim_gd
key ctrl+o;             shot code_nav_vim_ctrl_o
key K; sleep 1;         shot code_help_vim_K
key Escape
point_at answer "static int answer*" editor; sleep 0.3; xdotool mousemove_relative 3 2   # rest on it
sleep 1.5;              shot code_help_mouse_hover
xdotool mousemove 150 600            # away: the card closes
key ctrl+w
# Global mode (status bar mode, whatever has the focus): the explorer, viewer
# and search bar keys follow it; each panel has its own search bar, drawn like
# the editor search of the mode
xdotool mousemove 150 600 click 1    # focus the explorer
key ctrl+f; xdotool type --delay 60 "read"
                        shot notepad_find_typed
key F3;                 shot notepad_find_next      # the bar stays open
key Escape F6;          shot notepad_f6_viewer_focused
key ctrl+f; xdotool type --delay 60 "line 4"
                        shot notepad_preview_find   # find bar at the bottom of the preview
key Escape ctrl+Tab;    shot notepad_ctrl_tab_next_tab   # focus in the new tab
key ctrl+shift+Tab;     shot notepad_ctrl_shift_tab_back
key shift+F6
click Notepad bar;      shot global_mode_menu
click Emacs any
expect Emacs bar
xdotool mousemove 150 600 click 1
key ctrl+n ctrl+n;      shot emacs_explorer_ctrl_n
key alt+less;           shot emacs_explorer_first
key j g G;              shot emacs_strict_no_vim_keys   # strict: Vim letters do nothing
key ctrl+s; xdotool type --delay 60 "notes"
                        shot emacs_explorer_isearch
key ctrl+g;             shot emacs_explorer_isearch_cancelled   # back on the first row
key End ctrl+o; sleep 0.5; shot emacs_ctrl_o_dedicated   # editor panel opened, explorer keeps the focus
# Split view in the dedicated panel: C-x 3 / C-x 2 a second view, C-x 0 / C-x 1 back to one
xdotool mousemove 1050 400 click 1   # focus the editor text (dedicated panel)
key ctrl+x 3;           shot emacs_split_right      # the file in a second view, focused
key ctrl+x 2;           shot emacs_split_below      # a third view under it
key ctrl+x 0;           shot emacs_split_deleted    # this view closes, the others stay
key ctrl+x 1;           shot emacs_split_only       # one view left
xdotool mousemove 150 600 click 1    # back to the explorer
key ctrl+x o;           shot emacs_other_window
key ctrl+s; xdotool type --delay 60 "line 9"
                        shot emacs_preview_isearch  # I-search minibuffer in the preview
key ctrl+g
key ctrl+x Right;       shot emacs_cx_right_next_tab    # next-buffer: the next tab, focused
key ctrl+n;             shot emacs_tab_list_ctrl_n      # global mode keys in the Git list
key ctrl+x Left;        shot emacs_cx_left_back_to_preview
key question;           shot help_emacs_mode
key question
click Emacs bar
click Vim any
expect Vim bar
xdotool mousemove 150 600 click 1
key ctrl+w w;           shot vim_ctrl_w_next_panel
key ctrl+w W;           shot vim_ctrl_w_prev_panel
key ctrl+w w slash; xdotool type --delay 60 "line 7"
                        shot vim_preview_search     # "/" command line in the preview
key Return ctrl+w W G k k t; sleep 0.5
                        shot vim_t_dedicated        # README.md in the dedicated panel, focused
key ctrl+w v;           shot vim_split_right        # Ctrl+W v: a second view of README.md, its own cursor
key g g colon; xdotool type --delay 60 "sp"; key Return
                        shot vim_split_below        # :sp: a third view under it (top of the file)
key colon; xdotool type --delay 60 "only"; key Return
                        shot vim_split_only         # :only: the other views close
xdotool mousemove 150 600 click 1
key g t;                shot vim_gt_explorer        # preview notebook: next tab, the explorer keeps the focus
key g T;                shot vim_gT_explorer
key ctrl+w w g t;       shot vim_gt_preview         # from the preview: the focus goes into the new tab
key j;                  shot vim_tab_list_j         # global mode keys in the Git list
key g T ctrl+w W g;     shot vim_prefix_pending
xdotool mousemove 700 300 click 1    # another panel: the pending g is dropped
xdotool mousemove 150 600 click 1
key g;                  shot vim_prefix_not_carried # g alone: not gg
key Escape
click Vim bar
click Notepad any                    # back to it
expect Notepad bar
# Tasks: F7 runs the project's first task (make), its messages in the
# Build tab and in Problems; F8 opens the first one (underlined); Shift+F7
# lists the tasks
printf 'all:\n\t@echo "src/main.c:3:5: error: demo error"; echo "src/main.c:6:5: warning: demo warning"; exit 1\n.PHONY: all test\ntest:\n\t@echo ok\n' > "$FIX/work/Makefile"
key F7; sleep 1;        shot build_tab
key F8; sleep 0.5;      shot build_next_message
key x                                # an edit (Vim), for the question at the end
expect "*main.c [+]*"
key ctrl+shift+m;       shot build_in_problems      # the task's messages in the Problems tab too
key shift+F7;           shot task_picker
key Escape;             shot task_picker_closed
key F5; sleep 1;        shot debug_build_failed     # F5 builds first: the demo error stops it
key ctrl+t; sleep 1;    shot terminal
key ctrl+t; sleep 1;    shot terminal_tabs      # a second terminal: the tabs show
key ctrl+Page_Up;       shot terminal_prev_tab
key ctrl+shift+t; sleep 1; shot terminal_split  # a new pane below
key ctrl+shift+c;       shot terminal_copy      # nothing selected: nothing copied
key ctrl+shift+v; sleep 1; shot terminal_paste  # the clipboard to the shell
key ctrl+q;             shot quit_unsaved_changes  # main.c was edited: asks first
expect "*Without Saving*"
# Close Without Saving (Alt+W), once per edited file
for _ in 1 2 3 4; do kill -0 $APP 2>/dev/null || break; key alt+w; sleep 0.5; done

status=0
if [ -n "$missing" ]; then
    echo "ui-shots: FAIL - texts not shown:$missing"
    status=1
fi
if [ -n "$died" ]; then
    echo "ui-shots: FAIL - the application was gone from step $died on (crashed?)"
    status=1
fi
died=
if [ "$windows" -ne 1 ]; then
    echo "ui-shots: FAIL - the New File dialog opened a separate window ($windows windows)"
    status=1
fi
i=0
while kill -0 $APP 2>/dev/null && [ $i -lt 30 ]; do sleep 0.1; i=$((i + 1)); done
if kill -0 $APP 2>/dev/null; then
    echo "ui-shots: FAIL - Ctrl+Q did not quit the application"
    status=1
else
    wait $APP
    rc=$?
    APP=
    [ $rc -eq 0 ] || { echo "ui-shots: FAIL - application exited with code $rc"; status=1; }
fi

# --- Second session: one preview per file format (fixtures from tests/ui/formats.sh)
FMT="$FIX/formats"
mkdir -p "$FMT"
. "$ROOT/tests/ui/formats.sh"
cd "$FMT" || exit 1
TZ=UTC LOOKIN_DEBUG_PREVIEW=1 "$BIN" -s 1280x800 "$FMT" > "$OUT/app_formats.log" 2>&1 &
APP=$!
WIN=
i=0
while [ -z "$WIN" ] && [ $i -lt 50 ]; do
    sleep 0.2
    WIN=$(xdotool search --pid $APP 2>/dev/null | tail -1)
    i=$((i + 1))
done
if [ -z "$WIN" ]; then
    echo "ui-shots: FAIL - format session window did not open"
    status=1
else
    sleep 2
    xdotool windowfocus --sync "$WIN" 2>/dev/null
    format_scenario
    key ctrl+q
    i=0
    while kill -0 $APP 2>/dev/null && [ $i -lt 30 ]; do sleep 0.1; i=$((i + 1)); done
    if kill -0 $APP 2>/dev/null; then
        echo "ui-shots: FAIL - Ctrl+Q did not quit the format session"
        status=1
    else
        wait $APP || { echo "ui-shots: FAIL - format session exited with an error"; status=1; }
        APP=
    fi
fi

if [ -n "$died" ]; then
    echo "ui-shots: FAIL - the format session was gone from step $died on (crashed?)"
    status=1
fi

# Time from the selection to the preview on screen, per format
grep '^preview ' "$OUT/app_formats.log" | sed 's/^/  /'

# --- GTK warnings and criticals (the missing session bus is expected headless)
# Known, not yet understood (docs/previews.md, "Known issues"): after a wide table
# preview then narrower ones, GTK sometimes snapshots the trough of the
# preview's own scrollbar before allocating it. Nothing is drawn wrong. Only
# that exact message is tolerated.
cat "$OUT/app.log" "$OUT/app_formats.log" 2>/dev/null | grep -E 'WARNING|CRITICAL' |
    grep -v 'Unable to acquire session bus' |
    grep -v 'Trying to snapshot GtkGizmo .* without a current allocation' > "$OUT/warnings.log"
if [ -s "$OUT/warnings.log" ]; then
    echo "ui-shots: FAIL - GTK warnings/criticals (see $OUT/app.log, $OUT/app_formats.log):"
    sed 's/^/  /' "$OUT/warnings.log"
    status=1
fi

# --- Optional comparison with reference screenshots
if [ -n "${UI_BASELINE:-}" ]; then
    for f in "$SHOTS"/*.png; do
        name=$(basename "$f")
        case "$name" in *_terminal.png|*_terminal_*.png|*_animated.png) continue ;; esac   # prompt timing, animation frame vary
        ref="$UI_BASELINE/$name"
        if [ ! -f "$ref" ]; then
            echo "ui-shots: FAIL - no baseline for $name"
            status=1
            continue
        fi
        diff=$(compare -fuzz 10% -metric AE "$f" "$ref" /dev/null 2>&1 | cut -d' ' -f1)
        if [ "${diff%.*}" -gt "$TOLERANCE" ] 2>/dev/null; then
            echo "ui-shots: FAIL - $name differs from baseline ($diff pixels)"
            status=1
        fi
    done
fi

echo "ui-shots: $n screenshots in $SHOTS"
[ $status -eq 0 ] && echo "ui-shots: OK"
exit $status
