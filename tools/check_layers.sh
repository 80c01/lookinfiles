#!/bin/sh
# Enforce module layering (run by `make check`).
#
# Foundation modules are pure helpers: they must not include application
# headers, so they stay reusable and unit-testable without a display.
# Leaf UI modules may use AppData and foundation modules, but never the
# feature modules (file_list, viewer, editor, ui, workspace, ...).
set -eu
cd "$(dirname "$0")/.."

status=0

# Modules live in src/<dir>/<module>.c + .h; the entry point is in Rust
# (rust/lookin/src/app/main_app.rs, main_window.rs).
# A module is named by its file name, wherever its directory is.
SRC_C=$(find src -name '*.c' | sort)
SRC_CH=$(find src -name '*.[ch]' | sort)
# The modules ported to Rust (docs/rust.md) follow the same colour and font rules
SRC_RS=$(find rust/lookin/src -name '*.rs' | sort)

# The file of a module ($1: name, $2: c or h), empty if there is none
mod_file() {
    for f in "src/$1.$2" src/*/"$1.$2"; do
        if [ -f "$f" ]; then echo "$f"; return 0; fi
    done
    return 0
}

# Project headers included by a file, as module names (no directory)
included() {
    sed -n 's/^#include "\([a-z_0-9/]*\)\.h".*/\1/p' "$1" | sed 's|.*/||'
}

# Modules are in the directories of src/: none at the top
for f in src/*.[ch]; do
    [ -e "$f" ] || continue
    echo "layout: $f is at the top of src/ (put the module in a directory, docs/architecture.md)"
    status=1
done

# Module names are unique: the objects are flat in build/
dups=$(for f in $SRC_CH; do basename "$f"; done | sort | uniq -d)
for d in $dups; do
    echo "layout: $d exists in several directories of src/ (module names are unique)"
    status=1
done

# Project headers are included by their path from src/ ("canvas/canvas_doc.h"),
# never by a bare name that only resolves next to the including file
for f in $SRC_CH tests/*.c tests/*.h tools/*.c; do
    [ -f "$f" ] || continue  # a glob with no match
    for inc in $(sed -n 's/^#include "\([^"]*\)".*/\1/p' "$f"); do
        [ -f "src/$inc" ] && continue
        case "$f" in
            src/*) ;;
            *) [ -f "$(dirname "$f")/$inc" ] && continue ;;
        esac
        echo "includes: $f includes \"$inc\" (write the path from src/, e.g. \"core/i18n.h\")"
        status=1
    done
done

# module:allowed-project-headers (comma separated)
RULES="
app_paths:
remote_mounts:app_paths
ssh_target:
ssh_channel:i18n
ssh_watch:
ssh_trace:
ssh_link:ssh_target,ssh_channel,ssh_watch,ssh_trace,i18n
ssh_link_exec:ssh_link,ssh_channel,i18n
ssh_relay:ssh_target,ssh_link,ssh_channel,ssh_trace,app_paths,i18n
ssh_relay_helper:ssh_relay,ssh_trace,app_paths
ssh_relay_main:ssh_relay
ssh_process:ssh_channel
ssh_session:app_paths,i18n,ssh_target,ssh_link,ssh_channel,ssh_link_exec,ssh_process,ssh_relay
ssh_askpass:ssh_session
sftp_proto:i18n
sftp_client:sftp_proto,ssh_session,ssh_link,ssh_channel,i18n
vfs:sftp_client,sftp_proto,ssh_session,ssh_process,i18n
vfs_cache:vfs,app_paths,i18n
vfs_watch:vfs
i18n:
file_types:text_encoding,i18n
file_type_icons:
git_utils:palette,i18n,git_lib
git_remote:git_state,git_utils,ssh_session,vfs
git_worktree_remote:git_worktree,ssh_session,vfs
git_mirror:vfs,ssh_process,app_paths,i18n,git_remote,git_utils
git_lib:
git_log:git_utils,git_lib
git_worktree:git_lib,i18n
git_stage:git_lib,i18n,ssh_session,vfs
git_stats:git_lib
git_code_stats:git_lib
git_repo_info:git_lib,i18n
git_stash_tags:git_lib,git_utils
git_refs:
git_graph:
line_diff:
latex_log:
latex_root:
latex_synctex:
latex_edit:
task_parse:
task_def:
task_choice:task_def,app_paths
task_config:task_def,i18n
task_detect:task_def,task_config,vfs
task_remote:task_def,vfs,ssh_session,ssh_process,i18n
task_latex:task_def,vfs,latex_root
preview_cache:
path_kind:
pane_geometry:
split_ratio:
minimap_geometry:
ui_probe:
profile:
module_path:
memory_trim:profile
sysstat:
sysstat_host:sysstat
sysstat_remote:sysstat
diagnostics:i18n
proc_query:
countdown:
run_time:
disk_scan:disk_remote,vfs,ssh_process
disk_remote:
disk_volumes:i18n
remote_disks:disk_volumes,i18n
wsl_distros:
containers:
disk_stats:disk_scan,file_types,i18n
git_space:git_utils,disk_scan,git_remote,vfs
git_filter:git_utils,disk_scan
treemap_layout:
date_bins:
sunburst_layout:
dir_summary:file_types,text_encoding,i18n
dir_scan:file_types,vfs
file_save:vfs
line_comment:
editor_stamp:preview_cache,vfs,vfs_watch
hex_dump:
ps_convert:i18n
elf_info:i18n
zip_reader:i18n
gif_decoder:i18n
webp_decoder:
jpeg_decode:
ole_reader:i18n
ole_props:ole_reader,preview_doc,i18n
doc_reader:ole_reader,preview_doc,doc_writer,doc_pages,i18n
xls_reader:ole_reader,spreadsheet,i18n
ppt_reader:ole_reader,preview_doc,slide_render,i18n
mail_message:
mail_view:mail_message,preview_doc,i18n
mail_box:mail_message
mail_dir:mail_message,preview_doc,i18n
mail_msg:mail_message,ole_reader,rtf,i18n
mail_tnef:mail_message,mail_msg,i18n
mail_store:preview_doc,i18n
office97:ole_reader,ole_props,preview_doc,doc_reader,xls_reader,spreadsheet,ppt_reader,slide_render,mail_msg,mail_view,mail_message,i18n
docx:zip_reader,zip_xml,preview_doc,doc_writer,doc_pages,docx_styles,i18n
docx_styles:zip_reader,zip_xml,preview_doc,doc_writer
preview_doc:
doc_writer:preview_doc
doc_pages:doc_writer,preview_doc,i18n
odt_reader:zip_reader,zip_xml,doc_pages,doc_writer,odp_styles,preview_doc,i18n
csv:preview_doc,i18n
json_view:preview_doc,data_tree,i18n
data_tree:preview_doc,i18n
xml_view:preview_doc,data_tree,i18n
text_outline:preview_doc,i18n
toml_view:preview_doc,text_outline,data_tree,i18n
yaml_view:preview_doc,text_outline,data_tree,i18n
diff_view:preview_doc,i18n
side_diff:
archive_listing:zip_reader,i18n
archive_extract:app_paths,zip_reader,i18n
cert_view:preview_doc,i18n
card_view:preview_doc,i18n
log_view:preview_doc
exif:i18n
font_info:i18n
man_view:preview_doc,i18n
notebook:json_view,html_grid,i18n
ipynb_doc:json_view,notebook,html_grid,i18n
html_grid:html_text,i18n
ipynb_kernel:json_view
ipynb_python:
ipynb_outline:ipynb_doc,code_outline_tree,code_symbol
zip_xml:zip_reader
spreadsheet:zip_reader,zip_xml,preview_doc,i18n
odf:zip_reader,zip_xml,i18n
odp_reader:zip_reader,preview_doc,odp_styles,odp_geometry,odp_text,slide_render,i18n
odp_styles:zip_reader,zip_xml
odp_geometry:slide_render
odp_text:odp_styles,slide_render
pptx:zip_reader,zip_xml,preview_doc,pptx_shapes,slide_render,i18n
pptx_shapes:pptx_shapes_private,zip_reader,zip_xml,preview_doc,slide_render
pptx_build:pptx_shapes,pptx_shapes_private,preview_doc,slide_render
slide_render:preview_doc,i18n,png_encode
png_encode:
epub:zip_reader,zip_xml,i18n
rtf:i18n
sqlite_view:preview_doc,i18n
gettext_view:preview_doc,i18n
class_info:preview_doc,i18n
wasm_info:preview_doc,i18n
torrent_info:preview_doc,i18n
pyc_info:preview_doc,i18n
tfm_info:preview_doc,i18n
pcap_info:preview_doc,i18n
parquet_meta:i18n
parquet_pages:parquet_meta,i18n
parquet_view:parquet_meta,parquet_pages,preview_doc,i18n
media_tags:
media_tracks:i18n
media_player:media_tracks,i18n
track_menu:media_player,i18n
text_encoding:
vt_screen:
vt_pty:i18n
term_widget:vt_screen,vt_pty
preview_formats:i18n,odp_reader,odt_reader,mail_box,mail_message,mail_store,mail_tnef,mail_view,office97,file_types,text_encoding,preview_doc,docx,zip_reader,elf_info,hex_dump,csv,json_view,xml_view,toml_view,yaml_view,diff_view,archive_listing,cert_view,card_view,log_view,font_info,man_view,notebook,zip_xml,spreadsheet,odf,pptx,epub,rtf,sqlite_view,gettext_view,class_info,wasm_info,torrent_info,pyc_info,tfm_info,pcap_info,parquet_view
org_time:
org_doc:org_time
org_list:org_doc
org_table:org_doc
dunnet:
vim_keys:
nav_keys:
vim_regex:
vim_motion:
vim_parse:vim_keys
vim_ex:
vim_engine:vim_engine_private,vim_keys,vim_motion,text_tags
vim_engine_motions:vim_engine_private,vim_motion,vim_regex
vim_engine_insert:vim_engine_private,vim_keys,vim_motion
vim_engine_ops:vim_engine_private,vim_keys,vim_motion
vim_engine_normal:vim_engine_private,vim_keys,vim_motion
vim_engine_visual:vim_engine_private,vim_keys,vim_motion
vim_engine_ex:vim_engine_private,vim_ex,vim_keys,vim_motion,vim_regex
diff_gutter:git_utils,line_diff,palette
color_column:palette
filler_lines:palette
explorer_row:
code_symbol:i18n
code_scan_c:code_symbol
code_scan_tex:code_symbol,code_outline_tree
code_scan:code_symbol,code_scan_c,code_scan_tex
code_outline_tree:code_symbol,i18n
code_tags:code_symbol,json_view
code_index:code_symbol,code_scan,code_tags,git_utils
jump_list:
trash_restore:
note_types:
html_text:
tex_math:tex_symbols
tex_symbols:tex_math
math_paintable:tex_math,fonts,palette
notes_store:note_types,notebook_icons
notebook_icons:
canvas_doc:
canvas_geometry:
canvas_history:
canvas_rough_draw:canvas_doc,canvas_geometry,palette
canvas_text:canvas_doc,fonts,palette,text_tags
user_guide:
user_guide_search:user_guide,i18n
fuzzy_match:
folder_complete:
web_address:
web_keys:
web_engine:i18n,app_paths,module_path,profile,web_engine_module
web_engine_module:web_engine
web_engine_webkit:web_engine_module,web_engine,i18n,web_address
web_engine_win:web_engine,web_keys,web_address,dialog,app_paths,i18n
path_globs:
xml_text:
text_search:code_index,i18n
remote_search:text_search,code_index,ssh_session,vfs
deep_query:text_search,path_globs,file_types,i18n
deep_search:deep_query,deep_search_remote,remote_search,vfs,ssh_process
deep_search_remote:deep_query,text_search,code_index
deep_search_store:app_paths,deep_query,file_types,i18n
session_store:app_paths,layout_store
tab_tree:
settings_store:app_paths
palette:
image_theme:palette
fonts:
theme_store:fonts,palette,app_paths
text_tags:fonts,palette
lsp_protocol:code_symbol,json_view
lsp_edit:lsp_protocol,code_symbol
lsp_actions:lsp_protocol,json_view
lsp_fold:lsp_protocol,fold_ranges,json_view
lsp_highlight:json_view
lsp_selection:lsp_protocol,json_view
selection_ranges:code_symbol
fold_ranges:code_symbol
dap_protocol:lsp_protocol,json_view
dap_client:dap_protocol,lsp_protocol
debug_config:i18n
debug_launch:lsp_protocol,debug_config,ipynb_python
code_lint:file_types,lsp_protocol,preview_doc,json_view,toml_view,yaml_view,xml_view
lsp_client:lsp_protocol
lsp_config:code_symbol
layout_store:app_paths,tab_tree,i18n,split_ratio
layout_history_stack:layout_store,tab_tree
text_style:app_types,file_types,app_paths,palette,theme
theme:palette,fonts,theme_store,file_type_icons,icon_sets
markdown:app_types,fonts,text_tags,markdown_parse,md_show
md_show:md_out,markdown_link,markdown_table,math_paintable,inline_animation,icons,fonts
markdown_parse:md_out,markdown_table,image_utils,i18n
md_out:
markdown_link:
markdown_table:fonts,palette,markdown_link,md_out
html_tags:fonts,text_tags
html:app_types,html_text,image_utils,md_out,md_show,i18n
minimap:app_types,diff_gutter,line_diff,minimap_geometry,palette,preview_state
preview_doc_view:preview_doc,html,html_tags,markdown,image_utils,text_style,app_types,palette,fonts,text_tags
tree_nav:app_types
app_events:app_types
path_copy:app_types,app_events,git_utils,i18n
panels:app_types,app_events,nav_keys,split_menu,split_ratio
split_menu:i18n,palette,split_ratio
outline_pane:code_outline_tree,code_symbol,icons,panels,i18n,nav_keys
focus_route:app_types,app_events,nav_keys,panels
icons:file_type_icons,palette
icon_sets:app_paths,theme_store
icon_picker:icons
path_suggest:folder_complete,icons,palette
sparkline:palette
histogram:i18n,palette
add_button:palette
image_utils:webp_decoder
animation:gif_decoder,webp_decoder,image_utils
inline_animation:animation,image_utils
dialog:
frame_watch:profile
tab_drop:pane_geometry
after_frame:
explorer_tree:explorer_row,icons
remote_store:app_types,app_paths,notebook_icons,remote_mounts,ssh_session
remote_path:app_types,remote_store,ssh_session,app_events,vfs
preview_summary:app_types,remote_store,disk_volumes,remote_disks,wsl_distros,containers,explorer_row,note_types,canvas_doc,deep_search_store,file_types,i18n
fs_watch:app_types,app_events,git_utils,git_tab,preview_state,vfs,vfs_watch
preview_state:app_types
git_state:
"

for rule in $RULES; do
    mod=${rule%%:*}
    allowed=$(echo "$mod,${rule#*:}" | tr ',' '\n')
    for f in $(mod_file "$mod" c) $(mod_file "$mod" h); do
        for inc in $(included "$f"); do
            if ! echo "$allowed" | grep -qx "$inc"; then
                echo "layering: $f includes \"$inc.h\" (allowed: $(echo $allowed))"
                status=1
            fi
        done
    done
done

# notes_private.h is internal to the Notes view files
for f in $(grep -lE '#include "([a-z]+/)?notes_private.h"' $SRC_CH); do
    case "$(basename "$f")" in
        notes.c|notes_dialogs.c|notes_actions.c) ;;
        *) echo "layering: $f includes notes_private.h (internal to notes.c, notes_dialogs.c, notes_actions.c)"; status=1 ;;
    esac
done

# terminal_private.h is internal to the terminal panel files
for f in $(grep -lE '#include "([a-z]+/)?terminal_private.h"' $SRC_CH); do
    case "$(basename "$f")" in
        terminal.c|term_layout.c|terminal_private.h) ;;
        *) echo "layering: $f includes terminal_private.h (internal to terminal.c, term_layout.c)"; status=1 ;;
    esac
done

# editor_private.h is internal to the editor tab files
for f in $(grep -lE '#include "([a-z]+/)?editor_private.h"' $SRC_CH); do
    case "$(basename "$f")" in
        editor.c|editor_notebooks.c|editor_tab_menu.c|editor_remote.c) ;;
        *) echo "layering: $f includes editor_private.h (internal to editor.c, editor_notebooks.c, editor_tab_menu.c, editor_remote.c)"; status=1 ;;
    esac
done

# editor_modes_private.h is internal to the editor mode files
for f in $(grep -lE '#include "([a-z]+/)?editor_modes_private.h"' $SRC_CH); do
    case "$(basename "$f")" in
        editor_modes.c|editor_notepad.c|editor_emacs.c|editor_block_cursor.c|editor_vim.c|editor_org.c|editor_latex.c|editor_fold.c|editor_expand.c) ;;
        *) echo "layering: $f includes editor_modes_private.h (internal to editor mode files)"; status=1 ;;
    esac
done

# pptx_shapes_private.h is internal to the .pptx shape files
for f in $(grep -lE '#include "([a-z]+/)?pptx_shapes_private.h"' $SRC_CH); do
    case "$(basename "$f")" in
        pptx_shapes.c|pptx_build.c) ;;
        *) echo "layering: $f includes pptx_shapes_private.h (internal to pptx_shapes.c, pptx_build.c)"; status=1 ;;
    esac
done

# canvas_page_private.h is internal to the Canvas page files
for f in $(grep -lE '#include "([a-z]+/)?canvas_page_private.h"' $SRC_CH); do
    case "$(basename "$f")" in
        canvas_view.c|canvas_page.c|canvas_keys.c|canvas_drag.c|canvas_clip.c|canvas_menu.c|canvas_rotate.c) ;;
        *) echo "layering: $f includes canvas_page_private.h (internal to the Canvas page files)"; status=1 ;;
    esac
done

# ipynb_tab_private.h is internal to the Jupyter notebook tab files
for f in $(grep -lE '#include "([a-z]+/)?ipynb_tab_private.h"' $SRC_CH); do
    case "$(basename "$f")" in
        ipynb_tab.c|ipynb_save.c|ipynb_run.c|ipynb_bar.c|ipynb_tagbar.c|ipynb_fold.c|ipynb_select.c|ipynb_menu.c|ipynb_complete.c) ;;
        *) echo "layering: $f includes ipynb_tab_private.h (internal to ipynb_tab.c, ipynb_save.c, ipynb_run.c, ipynb_bar.c, ipynb_tagbar.c, ipynb_fold.c, ipynb_select.c, ipynb_menu.c, ipynb_complete.c)"; status=1 ;;
    esac
done

# Event subscribers are called through app_emit() (app_events.h), not directly,
# outside their own module and the entry point (main_window.rs, where they are
# subscribed; capi.rs declares those of C modules). The Rust file_list is in
# two files (file_list.rs, file_list_nav.rs).
for pair in update_path_label:topbar update_status_bar:status_bar \
            workspace_save_current:workspace workspace_apply_positions:workspace \
            refresh_listing:file_list; do
    fn=${pair%%:*}
    owner=${pair#*:}
    for f in $(grep -lE "\b$fn\(" $SRC_C $SRC_RS); do
        case "$(basename "$f")" in
            $owner.c|$owner.rs|main_window.rs|capi.rs) ;;
            file_list_nav.rs) [ "$owner" = file_list ] || { echo "layering: $f calls $fn() directly; use app_emit() (see app_events.h)"; status=1; } ;;
            *) echo "layering: $f calls $fn() directly; use app_emit() (see app_events.h)"; status=1 ;;
        esac
    done
done

# The explorer view changes through explorer_set_view() (tree_nav.c); only the
# workspace switch restores it directly.
for f in $(grep -lE 'app->sidebar_view = ' $SRC_C) $(grep -lE '(\(\*app\)|\bapp)\.sidebar_view = ' $SRC_RS); do
    case "$(basename "$f")" in
        tree_nav.c|workspace.c|tree_nav.rs|workspace.rs) ;;
        *) echo "layering: $f sets app->sidebar_view; use explorer_set_view() (tree_nav.h)"; status=1 ;;
    esac
done

# Every interaction stays inside the main window: no other top-level window
# (dialogs are AppDialog overlays, menus are popovers anchored in the window).
for f in $(grep -lE 'gtk_window_new|gtk_(alert|file|color|font)_dialog_new|gtk_file_chooser|gtk_message_dialog|gtk_dialog_new|gtk_app_chooser_dialog|GTK_TYPE_WINDOW|GTK_TYPE_DIALOG' $SRC_C); do
    echo "layering: $f opens a separate window; use AppDialog (dialog.h) inside the main window"
    status=1
done
# The same in the Rust modules, by their C names and their gtk4-rs names:
# only the entry point makes the window of the program (main_window.rs)
for f in $(grep -lE 'gtk_window_new|gtk_(alert|file|color|font)_dialog_new|gtk_file_chooser|gtk_message_dialog|gtk_dialog_new|gtk_app_chooser_dialog|GTK_TYPE_WINDOW|GTK_TYPE_DIALOG|\bWindow::(new|builder)\b|ApplicationWindow|\b(Alert|File|Color|Font|Message|AppChooser)Dialog\b|FileChooser|gtk4?::Dialog\b' $SRC_RS); do
    case "$f" in
        rust/lookin/src/app/main_window.rs) ;;
        *) echo "layering: $f opens a separate window; use AppDialog (dialog.h) inside the main window"; status=1 ;;
    esac
done

# Dependencies between the directories of src/ (dir:included-dirs), frozen at
# their current state: the feature directories are already tightly coupled, so
# a new dependency between two directories fails until it is listed here.
# Removing one is always welcome (then drop it from the list).
DIR_DEPS="
canvas:core,editor,explorer,theme,widgets
clock:core,theme
chrome:canvas,clock,code,core,debug,diskuse,editor,explorer,games,git,jupyter,latex,markup,media,notes,preview,search,sysmon,tasks,terminal,theme,widgets,workspace
code:core,editor,formats,git,markup,preview,theme,widgets
debug:code,core,editor,explorer,formats,jupyter,preview,tasks,theme,widgets
core:explorer,git,notes,terminal
diskuse:core,explorer,git,theme,widgets
editor:canvas,code,core,debug,explorer,games,git,latex,org,preview,search,terminal,theme,vim,widgets,workspace
explorer:chrome,code,core,diskuse,editor,formats,games,git,media,notes,preview,search,terminal,theme,widgets,workspace
formats:core,markup,preview
games:core,editor,explorer,theme,widgets
git:core,theme,widgets
jupyter:code,core,editor,formats,markup,theme,widgets
latex:core,editor,explorer,git,preview,tasks,theme,widgets
mail:core,office,preview
markup:core,media,theme
media:core,editor,preview,search,theme
notes:canvas,core,editor,explorer,preview,theme,widgets
office:core,formats,mail,preview
org:core,editor,markup,media,preview,theme
preview:canvas,chrome,code,core,diskuse,editor,explorer,formats,games,git,mail,markup,media,notes,office,org,search,theme,widgets
search:code,core,editor,explorer,theme,widgets
sysmon:core,git,theme,widgets
tasks:code,core,editor,git,latex,theme,widgets
terminal:core,editor,explorer,theme,widgets,workspace
theme:core
vim:theme
widgets:code,core,explorer,git,preview,theme
workspace:canvas,chrome,code,core,debug,diskuse,editor,explorer,games,git,jupyter,latex,media,preview,search,sysmon,tasks,terminal,theme,widgets
"
for d in src/*/; do
    dir=$(basename "$d")
    line=$(printf '%s\n' "$DIR_DEPS" | grep "^$dir:" || true)
    if [ -z "$line" ]; then
        echo "dirs: src/$dir/ has no entry in DIR_DEPS (tools/check_layers.sh)"
        status=1
        continue
    fi
    allowed=",${line#*:},"
    for f in "$d"*.[ch]; do
        for inc in $(sed -n 's/^#include "\([a-z_0-9]*\)\/[a-z_0-9]*\.h".*/\1/p' "$f" | sort -u); do
            [ "$inc" = "$dir" ] && continue
            case "$allowed" in
                *",$inc,"*) ;;
                *) echo "dirs: $f includes a header of $inc/, a new dependency of $dir/ (move the code down, emit an event, or list it in DIR_DEPS)"; status=1 ;;
            esac
        done
    done
done

# No new include cycles: two modules must not include each other's header.
# The remaining pairs are the explorer host and its sidebar views (the explorer
# dispatches keys/rows to the view, the view asks the explorer to navigate).
ALLOWED_CYCLES="bookmarks:file_list file_list:remote"
for c in $SRC_C; do
    a=$(basename "$c" .c)
    for h in $(included "$c"); do
        [ "$h" = "$a" ] && continue
        hc=$(mod_file "$h" c)
        [ -n "$hc" ] || continue
        included "$hc" | grep -qx "$a" || continue
        [ "$a" \< "$h" ] || continue
        case " $ALLOWED_CYCLES " in
            *" $a:$h "*) ;;
            *) echo "layering: include cycle $a.c <-> $h.c (use app_events or move the shared code down a layer)"; status=1 ;;
        esac
    done
done

# Colours come from the palette (palette.h: palette_color(), @role in CSS;
# theme values in theme_store),
# so that a theme can change them all: no colour literal elsewhere
for f in $(grep -lE '#[0-9a-fA-F]{6}\b' $SRC_CH $SRC_RS); do
    case "$(basename "$f")" in
        palette.c|palette.h|palette.rs|theme_store.c|theme_store.h|theme_store.rs) ;;
        *) echo "colours: $f has a colour literal; use a palette role (palette.h)"; status=1 ;;
    esac
done

# Fonts come from the font roles (fonts.h: @font_ui / @size_... in CSS,
# fonts_family() in C): no font family or pixel size written elsewhere
for f in $(grep -lE "font-family: *[^@ ]|font-size: *[0-9.]+px|\"family\", *\"[^@]|font_family=\\\\\"[a-zA-Z]|<tt>" $SRC_C $SRC_RS); do
    case "$(basename "$f")" in
        fonts.c|fonts.rs) ;;
        *) echo "fonts: $f sets a font family or size; use the font roles (fonts.h)"; status=1 ;;
    esac
done

# Bundled icons (icons/COPYING): single-colour symbolic SVGs without transforms,
# each listed in the GResource manifest
for f in icons/scalable/actions/*.svg; do
    if grep -q 'transform' "$f"; then
        echo "icons: $f uses a transform (not rendered by some GTK versions)"
        status=1
    fi
    if ! grep -q "scalable/actions/$(basename "$f")" icons/lookin.gresource.xml; then
        echo "icons: $f is missing from icons/lookin.gresource.xml"
        status=1
    fi
done

# Icon sets (icons/sets/<set>/): files named lookin-set-<icon>[-symbolic].svg,
# without transforms, each listed in the GResource manifest
for f in icons/sets/*/*.svg; do
    case "$(basename "$f")" in
        lookin-set-*.svg) ;;
        *) echo "icons: $f must be named lookin-set-<icon>.svg"; status=1 ;;
    esac
    if grep -q 'transform' "$f"; then
        echo "icons: $f uses a transform (not rendered by some GTK versions)"
        status=1
    fi
    if ! grep -q "sets/$(basename "$(dirname "$f")")/$(basename "$f")<" icons/lookin.gresource.xml; then
        echo "icons: $f is missing from icons/lookin.gresource.xml"
        status=1
    fi
done

[ $status -eq 0 ] && echo "Layering OK."
exit $status
