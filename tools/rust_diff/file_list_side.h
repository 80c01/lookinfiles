/* The C modules diff_file_list.c replaces (-Wl,--wrap): their calls
 * recorded, the bookmarks and remote rows toggled and appended. Included
 * by diff_file_list.c after its state (app, events, note()...). */
#ifndef FILE_LIST_SIDE_H
#define FILE_LIST_SIDE_H

void __wrap_bookmarks_append_rows(ExplorerRow* root, AppData* a);
void __wrap_bookmarks_append_rows(ExplorerRow* root, AppData* a) {
    (void)a;
    note("bookmarks_append", NULL);
    ExplorerRow* f = explorer_row_append_container(root, "bm_folder", "Folder", "Folder", "");
    gchar* p = g_build_filename(home, "w", "a", NULL);
    explorer_row_append(f, "bookmark", "a", "a", p);
    explorer_row_append(root, "bookmark", "w", "w", home);
    g_free(p);
}

gboolean __wrap_bookmarks_handle_row_toggled(AppData* a, ExplorerRow* row, gboolean expanded);
gboolean __wrap_bookmarks_handle_row_toggled(AppData* a, ExplorerRow* row, gboolean expanded) {
    (void)a;
    if (!explorer_row_is(row, "bm_folder")) return FALSE;
    g_string_append_printf(events, "[bookmarks_toggled %s %d]", row->name, expanded);
    return TRUE;
}

void __wrap_bookmarks_reexpand(AppData* a);
void __wrap_bookmarks_reexpand(AppData* a) {
    (void)a;
    note("bookmarks_reexpand", NULL);
}

void __wrap_bookmarks_refresh(AppData* a);
void __wrap_bookmarks_refresh(AppData* a) {
    (void)a;
    note("bookmarks_refresh", NULL);
}

void __wrap_bookmarks_activate_selected(AppData* a);
void __wrap_bookmarks_activate_selected(AppData* a) {
    (void)a;
    note("bookmarks_activate", NULL);
}

gboolean __wrap_remote_handle_row_toggled(AppData* a, ExplorerRow* row, gboolean expanded);
gboolean __wrap_remote_handle_row_toggled(AppData* a, ExplorerRow* row, gboolean expanded) {
    (void)a;
    if (!explorer_row_is(row, "remote")) return FALSE;
    g_string_append_printf(events, "[remote_toggled %s %d]", row->name, expanded);
    return TRUE;
}

void __wrap_remote_refresh(AppData* a);
void __wrap_remote_refresh(AppData* a) {
    note("remote_refresh", NULL);
    ExplorerRow* root = explorer_tree_get_root(a->tree);
    explorer_row_remove_children(root);
    ExplorerRow* m = explorer_row_append_container(root, "remote", "m1", "m1", "");
    explorer_row_append(m, "remote_hint", "hint", "hint", "");
    explorer_row_append(root, "remote_folder", "F", "F", "");
}

void __wrap_remote_activate_selected(AppData* a);
void __wrap_remote_activate_selected(AppData* a) {
    (void)a;
    note("remote_activate", NULL);
}

void __wrap_search_clear_explorer(AppData* a);
void __wrap_search_clear_explorer(AppData* a) {
    note("search_clear", a->base_dir);
}

void __wrap_search_forget_viewer_match(AppData* a);
void __wrap_search_forget_viewer_match(AppData* a) {
    (void)a;
    note("search_forget", NULL);
}

void __wrap_audio_preview_stop(AppData* a);
void __wrap_audio_preview_stop(AppData* a) {
    (void)a;
    note("audio_stop", NULL);
}

void __wrap_video_preview_stop(AppData* a);
void __wrap_video_preview_stop(AppData* a) {
    (void)a;
    note("video_stop", NULL);
}

void __wrap_video_tab_open(AppData* a, const gchar* name, const gchar* path);
void __wrap_video_tab_open(AppData* a, const gchar* name, const gchar* path) {
    (void)a;
    gchar* m = masked(path);
    g_string_append_printf(events, "[video_tab %s %s]", name, m);
    g_free(m);
}

void __wrap_editor_open_file(AppData* a, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* a, const gchar* name, const gchar* full) {
    (void)a;
    gchar* m = masked(full);
    g_string_append_printf(events, "[editor_open %s %s]", name, m);
    g_free(m);
}

void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name);
void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name) {
    (void)a;
    gchar* m = masked(path);
    g_string_append_printf(events, "[preview_set %s %s]", m, name != NULL ? name : "(null)");
    g_free(m);
}

const gchar* __wrap_preview_state_path(const AppData* a);
const gchar* __wrap_preview_state_path(const AppData* a) {
    (void)a;
    return preview_path;
}

gint __wrap_preview_state_kind(const AppData* a);
gint __wrap_preview_state_kind(const AppData* a) {
    (void)a;
    return preview_kind;
}

#endif /* FILE_LIST_SIDE_H */
