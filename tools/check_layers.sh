#!/bin/sh
# Enforce module layering (run by `make check`).
#
# Foundation modules are pure helpers: they must not use application
# modules, so they stay reusable and unit-testable without a display.
# Leaf UI modules may use AppData and foundation modules, but never the
# feature modules (file_list, viewer, editor, ui, workspace, ...). The
# dependencies of the Rust modules are checked by tools/check_deps.py.
set -eu
cd "$(dirname "$0")/.."

status=0

# The modules are rust/lookin/src/<dir>/<module>.rs; the few files left in
# C are in src/<dir>/ with their headers (docs/rust.md)
SRC_C=$(find src -name '*.c' | sort)
SRC_CH=$(find src -name '*.[ch]' | sort)
SRC_RS=$(find rust/lookin/src -name '*.rs' | sort)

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

# Dependencies between the Rust modules and their directories: layer rules,
# directories, cycles, private modules (tools/check_deps.py)
python3 tools/check_deps.py || status=1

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
