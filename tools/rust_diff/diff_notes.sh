#!/bin/sh
# Build and run the differential test of the notes family (notes.c,
# notes_actions.c, notes_dialogs.c: tools/rust_diff/diff_notes.c): their
# old C at <old> (the port's parent) in one file, the functions the module
# calls wrapped.
# usage: tools/rust_diff/diff_notes.sh <old> [run args...]   (BUILD_DIR as rust_difftest.sh)
set -e
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
old=$1
shift
BUILD_DIR=${BUILD_DIR:-build}
case $BUILD_DIR in /*) ;; *) BUILD_DIR=$ROOT/$BUILD_DIR ;; esac
mkdir -p "$BUILD_DIR/difftest"
src=$BUILD_DIR/difftest/notes_old.c
for m in notes notes_actions notes_dialogs; do git -C "$ROOT" show "$old:src/notes/$m.c"; done > "$src"
w=
for f in time editor_open_file editor_tab_label_update editor_apply_language canvas_view_open canvas_view_save \
         canvas_view_close_path canvas_view_path_moved preview_state_path load_file_content; do
    w="$w -Wl,--wrap=$f"
done
EXTRA_LDFLAGS="$w" BUILD_DIR=$BUILD_DIR sh "$ROOT/tools/rust_difftest.sh" src/notes/notes.c "$src" \
    "$ROOT/tools/rust_diff/diff_notes.c" "$@"
