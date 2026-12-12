/* Differential test of editor (tools/rust_difftest.sh src/editor/editor.c),
 * on the frame of gtk_side.h (each side in a process, an X server and a
 * folder of its own, the cwd there).
 *
 * Each round: a window with the viewer box (the preview notebook: a fixed
 * first page, its switch-page handler on_editor_switch_page_changed) and
 * the editor panel (a box, hidden or shown, empty or with an editor
 * notebook of editor_notebook_new()), a fresh AppData (a workspace or two,
 * the dedicated panel or not, Update Preview on or off, a default mode, a
 * text buffer for the viewer's messages). Files in the side's folder: text
 * (LF, CRLF, final break or not), C, Markdown and Org files, an image, a
 * file over the editing cap, a binary file, a Latin-1 file, a missing
 * file; files under the configuration folder (buffers saved as they
 * change).
 *
 * Random steps over every function of editor.c: opening (file, text file,
 * dedicated with or without a widget keeping the focus, at a line and
 * index, the open hook set or not and its answer, buffers, untitled tabs
 * with an extension or not, in the preview notebook or an editor
 * notebook), split (each direction, the current tab), a view added, the
 * other views closed, find, centre, the current tab (the focus, the last
 * focused tab), page switches, closing (a tab, a page, the current one;
 * with changes: the dialog answered either way), the workspace's tabs
 * detached and attached back, confirm discard for the workspace, the tabs
 * freed, mode, the dedicated panel set / toggled, saves (current, forced,
 * all buffers; the file changed on disk meanwhile; a missing folder),
 * preview updates paused or not, writes, line numbers, the language,
 * typing (the modified-changed handler), NULL arguments.
 * code_intel_attach / _detach / _provides (C: no language server) and
 * latex_build_saved / _show_pdf (C) are wrapped and logged. Compared after
 * each step: every notebook (pages: tab name / label, current page), the
 * tabs (name, path, buffer, mode, line ending, final break, paused,
 * notebook, text, modified, cursor, line numbers, wrap, language), the
 * current and last focused tab, the panels' visibility, the AppData fields
 * the module writes (dedicated, workspaces' editors and page, file dirty),
 * the preview's path, the viewer's text, the files on disk, the focus, the
 * notice, the events, the results, every message logged.
 *
 * Build: EXTRA_CFLAGS: -Deditor_open_contents=c_editor_open_contents (the
 *   header's functions are renamed by the script); EXTRA_LDFLAGS:
 *   -Wl,--wrap= code_intel_attach, code_intel_detach, code_intel_provides,
 *   latex_build_saved, latex_build_show_pdf
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor.h"
#include "editor/editor_private.h"
#include "editor/editor_watch.h"
#include "explorer/fs_watch.h"
#include "core/app_events.h"
#include "core/text_encoding.h"
#include "preview/preview_state.h"
#include "widgets/diff_gutter.h"
#include "widgets/dialog.h"
#include "gtk_side.h"
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif
#include <string.h>

/* The old C (its functions renamed by the script) */
EditorTab* c_editor_current_tab(AppData* app);
void c_editor_toggle_line_numbers(AppData* app, EditorTab* tab);
void c_editor_set_tab_mode(AppData* app, EditorTab* tab, EditorMode mode);
void c_on_editor_modified_changed(GtkTextBuffer* buffer, gpointer data);
void c_editor_apply_language(GtkTextBuffer* buffer, const gchar* name);
void c_editor_open_file(AppData* app, const gchar* name, const gchar* full);
void c_editor_set_open_hook(EditorOpenHook hook);
void c_editor_open_text_file(AppData* app, const gchar* name, const gchar* full);
EditorTab* c_editor_open_buffer(AppData* app, const gchar* name, EditorMode mode);
EditorTab* c_editor_open_untitled(AppData* app, GtkNotebook* nb, EditorMode mode);
EditorTab* c_editor_open_untitled_as(AppData* app, GtkNotebook* nb, EditorMode mode, const gchar* extension);
EditorTab* c_editor_open_dedicated(AppData* app, const gchar* name, const gchar* full, GtkWidget* keep_focus);
EditorTab* c_editor_find_tab(AppData* app, const gchar* path);
EditorTab* c_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
void c_editor_center_cursor(EditorTab* tab);
void c_on_editor_switch_page_changed(GtkNotebook* notebook, GtkWidget* page, guint page_num, gpointer data);
gboolean c_editor_confirm_discard(AppData* app, EditorTab* tab);
void c_editor_close_tab(AppData* app, EditorTab* tab);
void c_editor_close_page(AppData* app, gint page);
void c_editor_close_current(AppData* app);
void c_editor_save_all_buffers(AppData* app);
gboolean c_editor_save_current(AppData* app);
gboolean c_editor_save_current_force(AppData* app);
gboolean c_editor_tab_updates_preview(const EditorTab* tab);
gboolean c_editor_preview_paused(AppData* app, const gchar* path);
void c_editor_set_preview_paused(AppData* app, EditorTab* tab, gboolean paused);
void c_editor_set_all_preview_paused(AppData* app, gboolean paused);
gboolean c_editor_tab_write(EditorTab* tab, const gchar* path, GError** error);
GtkWidget* c_editor_detach_tabs(AppData* app);
void c_editor_attach_tabs(AppData* app, GList* editors, GtkWidget* panel);
void c_editor_free_tabs(AppData* app, GList* editors, gboolean detach_first);
gboolean c_editor_confirm_discard_workspace(AppData* app, GList* editors);
void c_editor_toggle_dedicated(AppData* app);
void c_editor_set_dedicated(AppData* app, gboolean dedicated);
void c_editor_split_tab(AppData* app, EditorTab* tab, EditorMoveDirection dir);
EditorTab* c_editor_add_view(AppData* app, EditorTab* tab, GtkNotebook* nb);
gint c_editor_close_other_views(AppData* app, EditorTab* tab);
void c_editor_open_contents(AppData* app, const gchar* name, const gchar* full, gchar* contents, gsize len);

/* The functions of editor.h the old C calls that other modules define
 * (renamed by the script with the header's): the real ones */
GPtrArray* c_editor_get_all_notebooks(AppData* app);
GPtrArray* c_editor_get_all_notebooks(AppData* app) {
    return editor_get_all_notebooks(app);
}
void c_editor_move_tab_dedicated(AppData* app, EditorTab* tab);
void c_editor_move_tab_dedicated(AppData* app, EditorTab* tab) {
    editor_move_tab_dedicated(app, tab);
}
void c_editor_move_other_pages(AppData* app, gboolean dedicated);
void c_editor_move_other_pages(AppData* app, gboolean dedicated) {
    editor_move_other_pages(app, dedicated);
}
gboolean c_editor_page_is_movable(GtkWidget* page);
gboolean c_editor_page_is_movable(GtkWidget* page) {
    return editor_page_is_movable(page);
}
GtkWidget* c_editor_notebook_new(AppData* app);
GtkWidget* c_editor_notebook_new(AppData* app) {
    return editor_notebook_new(app);
}

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define ID_KEY "diff-id"

static GString* events;
static gchar* dir;    /* this side's folder (the sides run at once) */
static gchar* cfgdir; /* this side's folder under the configuration folder */
static AppData* app;
static GtkWidget* win;
static GtkWidget* keep_widget; /* an entry beside the panels */
static gint lazy, hook_mode, answer;
static GList* hidden_editors; /* the tabs detached (a workspace switch) */
static GtkWidget* hidden_panel;

void __wrap_code_intel_attach(AppData* a, EditorTab* tab);
void __wrap_code_intel_attach(AppData* a, EditorTab* tab) {
    (void)tab;
    g_string_append_printf(events, "[intel attach %d]", a == app);
}
void __wrap_code_intel_detach(AppData* a, EditorTab* tab);
void __wrap_code_intel_detach(AppData* a, EditorTab* tab) {
    (void)tab;
    g_string_append_printf(events, "[intel detach %d]", a == app);
}
gboolean __wrap_code_intel_provides(AppData* a, EditorTab* tab, gint when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* a, EditorTab* tab, gint when, const gchar* provider) {
    (void)a;
    (void)tab;
    (void)when;
    (void)provider;
    return FALSE;
}

static gchar* rel(const gchar* path) {
    if (path == NULL) return g_strdup("(null)");
    gchar* s = g_strdup(path);
    const gchar* const from[] = {cfgdir, dir};
    const gchar* const to[] = {"$CFG", "$D"};
    for (gint i = 0; i < 2; i++) {
        gchar** parts = g_strsplit(s, from[i], -1);
        g_free(s);
        s = g_strjoinv(to[i], parts);
        g_strfreev(parts);
    }
    return s;
}

void __wrap_latex_build_saved(AppData* a, const gchar* path);
void __wrap_latex_build_saved(AppData* a, const gchar* path) {
    gchar* p = rel(path);
    g_string_append_printf(events, "[latex saved %d %s]", a == app, p);
    g_free(p);
}
void __wrap_latex_build_show_pdf(AppData* a, const gchar* path);
void __wrap_latex_build_show_pdf(AppData* a, const gchar* path) {
    gchar* p = rel(path);
    g_string_append_printf(events, "[latex pdf %d %s]", a == app, p);
    g_free(p);
}

static void on_event(AppData* a, gint e) {
    g_string_append_printf(events, "[event %d %d]", e, a == app);
}
#define HANDLER(name, ev) \
    static void name(AppData* a) { on_event(a, ev); }
HANDLER(on_chrome, APP_EVENT_CHROME_CHANGED)
HANDLER(on_status, APP_EVENT_STATUS_CHANGED)
HANDLER(on_layout, APP_EVENT_LAYOUT_CHANGED)
HANDLER(on_rebuilt, APP_EVENT_LAYOUT_REBUILT)
HANDLER(on_files, APP_EVENT_FILES_CHANGED)
HANDLER(on_stale, APP_EVENT_PREVIEW_STALE)

/* Each editor notebook made: its switch-page handler the side's (the
 * Rust editor_notebook_new() connects the Rust one) */
static void notebook_hook(AppData* a, GtkNotebook* nb) {
    if (!C) return;
    g_signal_handlers_disconnect_by_func(nb, on_editor_switch_page_changed, a);
    g_signal_connect(nb, "switch-page", G_CALLBACK(c_on_editor_switch_page_changed), a);
}

static gboolean open_hook(AppData* a, const gchar* name, const gchar* full, gboolean dedicated) {
    gchar* p = rel(full);
    g_string_append_printf(events, "[hook %d %s %s %d -> %d]", a == app, name != NULL ? name : "(null)", p, dedicated,
                           hook_mode == 2);
    g_free(p);
    return hook_mode == 2;
}

/* A widget's name in the records: its ID_KEY, given at first sight */
static const gchar* id_of(GtkWidget* w) {
    if (w == NULL) return "null";
    const gchar* id = g_object_get_data(G_OBJECT(w), ID_KEY);
    if (id == NULL) {
        gchar* n = g_strdup_printf("%s%d", GTK_IS_NOTEBOOK(w) ? "nb" : GTK_IS_TEXT_VIEW(w) ? "view" : "w", ++lazy);
        g_object_set_data_full(G_OBJECT(w), ID_KEY, n, g_free);
        id = n;
    }
    return id;
}

static const gchar* tab_name(EditorTab* t) {
    if (t == NULL) return "null";
    for (GList* l = app->editors; l != NULL; l = l->next) {
        if (l->data == t) return id_of(t->container);
    }
    for (GList* l = hidden_editors; l != NULL; l = l->next) {
        if (l->data == t) return id_of(t->container);
    }
    return "?";
}

static const gchar* const FILES[] = {"notes.txt", "dos.txt", "main.c", "doc.md", "plan.org", "pic.png", "big.txt",
                                     "blob.bin", "latin.txt", "missing.txt", "x.tex", "sub/inner.txt", "Notes.TXT"};
static const gchar* const BUFFERS[] = {"*scratch*", "*Messages*", "*dungeon*", "notes.txt", ""};

static void write_file(const gchar* base, const gchar* name, const gchar* data, gssize len) {
    gchar* p = g_build_filename(base, name, NULL);
    gchar* d = g_path_get_dirname(p);
    g_mkdir_with_parents(d, 0755);
    g_file_set_contents(p, data, len, NULL);
    g_free(d);
    g_free(p);
}

static void files_make(void) {
    gtk_side_remove_tree(dir);
    gtk_side_remove_tree(cfgdir);
    g_mkdir_with_parents(dir, 0755);
    g_mkdir_with_parents(cfgdir, 0755);
    write_file(dir, "notes.txt", "first line\nsecond é line\nthird\n", -1);
    write_file(dir, "dos.txt", "one\r\ntwo\r\nthree", -1);
    write_file(dir, "main.c", "int main(void) {\n    return 0;\n}\n", -1);
    write_file(dir, "doc.md", "# Title\n\nSome *text*.\n", -1);
    write_file(dir, "plan.org", "* TODO thing\n** DONE other\n", -1);
    write_file(dir, "pic.png", "\x89PNG\r\n\x1a\n\0\0\0\rIHDR", 16);
    gchar* big = g_malloc(EDIT_MAX_BYTES + 10);
    memset(big, 'a', EDIT_MAX_BYTES + 10);
    write_file(dir, "big.txt", big, EDIT_MAX_BYTES + 10);
    g_free(big);
    write_file(dir, "blob.bin", "ab\0\x01\x02\xff\xfe\0\0cd", 12);
    write_file(dir, "latin.txt", "caf\xe9 cr\xe8me\n", -1);
    write_file(dir, "x.tex", "\\documentclass{article}\n", -1);
    write_file(dir, "sub/inner.txt", "inner\n", -1);
    write_file(cfgdir, "notes.txt", "config note\n", -1);
    write_file(cfgdir, "keys.conf", "a = b\n", -1);
}

/* A path for the open functions: a file of the side's folder or of the
 * configuration folder, at times written oddly */
static gchar* some_path(gchar** name_out) {
    gint k = gtk_side_pick(10);
    if (k == 0) {
        *name_out = g_strdup(gtk_side_pick(2) ? "notes.txt" : "keys.conf");
        return g_build_filename(cfgdir, *name_out, NULL);
    }
    const gchar* f = FILES[gtk_side_pick(G_N_ELEMENTS(FILES))];
    gchar* base = g_path_get_basename(f);
    *name_out = gtk_side_pick(12) == 0 ? g_strdup("shown name") : base;
    if (*name_out != base) g_free(base);
    if (k == 1) return g_strdup_printf("%s/./%s", dir, f); /* not canonical */
    return g_build_filename(dir, f, NULL);
}

static EditorTab* some_tab(void) {
    guint n = g_list_length(app->editors);
    if (n == 0 || gtk_side_pick(12) == 0) return NULL;
    return g_list_nth_data(app->editors, gtk_side_pick(n));
}

static GtkNotebook* some_notebook(void) {
    GPtrArray* nbs = editor_get_all_notebooks(app);
    GtkNotebook* nb = NULL;
    gint k = gtk_side_pick(nbs->len + 2);
    if (k < (gint)nbs->len) nb = g_ptr_array_index(nbs, k);
    else if (k == (gint)nbs->len) nb = GTK_NOTEBOOK(app->notebook);
    g_ptr_array_unref(nbs);
    return nb;
}

static GtkWidget* find_dialog(GtkWidget* w) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, APP_TYPE_DIALOG)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* in = find_dialog(c);
        if (in != NULL) return in;
    }
    return NULL;
}

static void describe(GtkWidget* w, GString* out) {
    if (GTK_IS_BUTTON(w)) {
        g_string_append_printf(out, " <%s>", gtk_button_get_label(GTK_BUTTON(w)));
        return;
    }
    if (GTK_IS_LABEL(w)) g_string_append_printf(out, " '%s'", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) describe(c, out);
}

/* Answers the dialog (closing a tab with changes) as picked */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog(gtk_window_get_child(GTK_WINDOW(win)));
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    g_string_append(events, "[dialog");
    describe(dialog, events);
    g_string_append_printf(events, " -> %d]", answer);
    app_dialog_response(APP_DIALOG(dialog), answer == 0 ? APP_RESPONSE_OK : answer == 1 ? APP_RESPONSE_CANCEL
                                                                                         : APP_RESPONSE_DELETE_EVENT);
    return G_SOURCE_CONTINUE;
}

static void file_of(GString* s, const gchar* base, const gchar* name) {
    gchar* p = g_build_filename(base, name, NULL);
    gchar* text = NULL;
    gsize len = 0;
    if (g_file_get_contents(p, &text, &len, NULL)) {
        gchar* c = len > 200 ? g_strdup_printf("%zu bytes", len) : g_strescape(text, NULL);
        g_string_append_printf(s, " file %s=%s", name, c);
        g_free(c);
        g_free(text);
    } else {
        g_string_append_printf(s, " file %s none", name);
    }
    g_free(p);
}

static void tab_dump(GString* s, EditorTab* t) {
    gchar* p = rel(t->path);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(t->buffer, &a, &b);
    gchar* text = gtk_text_buffer_get_text(t->buffer, &a, &b, FALSE);
    gchar* esc = g_strescape(text, NULL);
    gtk_text_buffer_get_iter_at_mark(t->buffer, &a, gtk_text_buffer_get_insert(t->buffer));
    gchar* fb = t->final_break != NULL ? g_strescape(t->final_break, NULL) : g_strdup("(null)");
    g_string_append_printf(s, "\n  tab %s name %s path %s buf %d mode %d tm %d le %s fb %s paused %d nb %s mod %d "
                           "cursor %d ln %d wrap %d text %s",
                           tab_name(t), t->name != NULL ? t->name : "(null)", p, t->is_buffer, t->mode, t->text_mode,
                           t->line_ending != NULL ? t->line_ending : "(null)", fb, t->preview_paused, id_of(t->nb),
                           gtk_text_buffer_get_modified(t->buffer), gtk_text_iter_get_offset(&a),
                           diff_gutter_get_line_numbers(t->view),
                           gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(t->view)), esc);
#ifdef HAVE_GSV
    if (GTK_SOURCE_IS_BUFFER(t->buffer)) {
        GtkSourceLanguage* lang = gtk_source_buffer_get_language(GTK_SOURCE_BUFFER(t->buffer));
        g_string_append_printf(s, " lang %s hl %d", lang != NULL ? gtk_source_language_get_id(lang) : "-",
                               gtk_source_buffer_get_highlight_syntax(GTK_SOURCE_BUFFER(t->buffer)));
    }
#endif
    if (t->tab_label != NULL) {
        GString* lab = g_string_new(NULL);
        describe(t->tab_label, lab);
        g_string_append_printf(s, " label%s", lab->str);
        g_string_free(lab, TRUE);
    }
    g_free(fb);
    g_free(esc);
    g_free(text);
    g_free(p);
}

static void notebook_dump(GString* s, GtkNotebook* nb) {
    g_string_append_printf(s, "\n  %s cur %d:", id_of(GTK_WIDGET(nb)), gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        GtkWidget* child = gtk_notebook_get_nth_page(nb, i);
        g_string_append_printf(s, " %s%s", id_of(child),
                               gtk_notebook_get_tab_reorderable(nb, child) ? "r" : "");
    }
}

static void state_dump(GString* s) {
    g_string_append_printf(s, "\n events %s", events->str);
    g_string_truncate(events, 0);
    notebook_dump(s, GTK_NOTEBOOK(app->notebook));
    GPtrArray* nbs = editor_get_all_notebooks(app);
    for (guint i = 0; i < nbs->len; i++) notebook_dump(s, g_ptr_array_index(nbs, i));
    g_ptr_array_unref(nbs);
    for (GList* l = app->editors; l != NULL; l = l->next) tab_dump(s, l->data);
    g_string_append_printf(s, "\n hidden %u", g_list_length(hidden_editors));
    for (GList* l = hidden_editors; l != NULL; l = l->next) tab_dump(s, l->data);
    g_string_append_printf(s, "\n last %s panel %s vis %d viewer %d dedicated %d ednb %s dirty %d",
                           tab_name(app->last_focused_editor), id_of(gtk_widget_get_first_child(app->editor_box)),
                           gtk_widget_get_visible(app->editor_box), gtk_widget_get_visible(app->viewer_box),
                           app->editor_dedicated, id_of(app->editor_notebook), app->file_dirty);
    for (gint i = 0; i < app->num_workspaces; i++) {
        VirtualLayout* ws = &app->workspaces[i];
        g_string_append_printf(s, " ws%d(%d ded %d page %d)", i, g_list_length(ws->editors), ws->editor_dedicated,
                               ws->notebook_page);
    }
    gchar* pv = rel(preview_state_path(app));
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(app->buffer, &a, &b);
    gchar* vt = gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
    gchar* vr = rel(vt);
    gboolean undo = FALSE;
    const gchar* notice = app_notice_get(app, &undo, NULL);
    gchar* nr = rel(notice);
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    EditorTab* focus_tab = NULL;
    for (GList* l = app->editors; l != NULL; l = l->next) {
        if (((EditorTab*)l->data)->view == focus) focus_tab = l->data;
    }
    g_string_append_printf(s, "\n preview %s viewer '%s' notice '%s' focus %s",
                           pv, vr, nr, focus == keep_widget ? "keep" : focus_tab != NULL ? tab_name(focus_tab)
                                                                  : focus == NULL ? "none" : "other");
    g_free(nr);
    g_free(vr);
    g_free(vt);
    g_free(pv);
    static const gchar* const WATCHED[] = {"notes.txt", "dos.txt", "main.c", "doc.md", "out.txt", "sub/new.txt",
                                           "Untitled-1"};
    for (guint i = 0; i < G_N_ELEMENTS(WATCHED); i++) file_of(s, dir, WATCHED[i]);
    file_of(s, cfgdir, "notes.txt");
    file_of(s, cfgdir, "keys.conf");
}

static void world_new(guint round) {
    files_make();
    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(dir);
    app->num_workspaces = 1 + gtk_side_pick(2);
    app->current_ws = gtk_side_pick(4) == 0 ? -1 : 0;
    app->settings.update_preview = gtk_side_pick(4) != 0;
    app->default_editor_mode = gtk_side_pick(3);
    app->editor_dedicated = gtk_side_pick(2);
    app->buffer = gtk_text_buffer_new(NULL);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 900, 500);
    app->window = GTK_WINDOW(win);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    keep_widget = gtk_entry_new();
    gtk_box_append(GTK_BOX(box), keep_widget);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->viewer_box, TRUE);
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    g_object_set_data_full(G_OBJECT(app->notebook), ID_KEY, g_strdup("preview-nb"), g_free);
    GtkWidget* first = gtk_label_new("preview");
    g_object_set_data_full(G_OBJECT(first), ID_KEY, g_strdup("preview-page"), g_free);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), first, gtk_label_new("Preview"));
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_widget_set_visible(app->viewer_box, gtk_side_pick(4) != 0);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->editor_box, TRUE);
    gtk_box_append(GTK_BOX(box), app->editor_box);
    editor_set_notebook_hook(notebook_hook);
    if (gtk_side_pick(2)) {
        app->editor_notebook = editor_notebook_new(app);
        g_object_set_data_full(G_OBJECT(app->editor_notebook), ID_KEY, g_strdup("panel-nb"), g_free);
        gtk_box_append(GTK_BOX(app->editor_box), app->editor_notebook);
    }
    gtk_widget_set_visible(app->editor_box, gtk_side_pick(2));
    /* (the questions show in the window's dialog overlay) */
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    g_signal_connect(app->notebook, "switch-page", G_CALLBACK(CALL(on_editor_switch_page_changed)), app);
    hook_mode = gtk_side_pick(3);
    CALL(editor_set_open_hook)(hook_mode == 0 ? NULL : open_hook);
    gtk_window_present(GTK_WINDOW(win));
    for (gint i = 0; i < 400 && !gtk_window_is_active(GTK_WINDOW(win)); i++) gtk_side_wait(win, 5);
    gtk_side_wait(win, 20);
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "round %u ws %d/%d up %d mode %d ded %d hook %d", round, app->current_ws,
                           app->num_workspaces, app->settings.update_preview, app->default_editor_mode,
                           app->editor_dedicated, hook_mode);
    state_dump(s);
    gtk_side_record("start", s->str);
    g_string_free(s, TRUE);
}

static void world_free(void) {
    fs_watch_free(app);
    if (hidden_editors != NULL || hidden_panel != NULL) {
        CALL(editor_attach_tabs)(app, g_list_concat(app->editors, hidden_editors), NULL);
        if (hidden_panel != NULL) g_object_unref(hidden_panel);
        hidden_editors = NULL;
        hidden_panel = NULL;
    }
    /* Every tab's watch dropped (the tabs set aside are back in the list):
     * none left to call on app once freed */
    editor_watch_free(app);
    /* As a workspace closes: the tabs taken out of the window and freed
     * (the Rust function: the same frees), then the window */
    editor_free_tabs(app, app->editors, TRUE);
    app->editors = NULL;
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 10);
    for (gint i = 0; i < app->num_workspaces; i++) app->workspaces[i].editors = NULL;
    editor_watch_free(app); /* a check the wait above scheduled */
    g_object_unref(app->buffer);
    app->buffer = NULL;
    g_free(app->base_dir);
    app->base_dir = NULL;
    /* Not freed: a file monitor or check of a tab's buffer left behind may
     * still call the watch with it (it then finds no tab) */
    app = NULL;
    gtk_side_logged(); /* (the frees' messages are not the module's) */
}

/* Whether editor_open_at(app, path, line, index) would put the cursor
 * inside a UTF-8 character (the line of the open tab's buffer, else of the
 * file; line and index clamped as it does): the C gives that index to GTK,
 * which aborts */
static gboolean mid_char(AppData* app, const gchar* path, gint line, gint index) {
    if (path == NULL) return FALSE;
    gchar* text = NULL;
    EditorTab* t = app != NULL ? CALL(editor_find_tab)(app, path) : NULL;
    if (t != NULL && t->buffer != NULL) {
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(t->buffer, &a, &b);
        text = gtk_text_buffer_get_text(t->buffer, &a, &b, TRUE);
    } else {
        gsize size = 0;
        if (!g_file_get_contents(path, &text, &size, NULL)) return FALSE;
        if (!g_utf8_validate(text, (gssize)size, NULL)) {
            /* read as another encoding, converted as editor_open_contents does */
            gchar* utf8 = text_encoding_to_utf8(text, size, NULL);
            g_free(text);
            text = utf8;
            size = strlen(text);
        }
        /* the buffer holds the lines without the final break */
        text[size - strlen(text_final_break(text, size))] = '\0';
    }
    gchar** lines = g_strsplit(text, "\n", -1);
    gint n = (gint)g_strv_length(lines);
    gint l = MIN(MAX(line, 0), n - 1);
    const gchar* ln = lines[l];
    gint len = (gint)strcspn(ln, "\r");
    gint i = MIN(MAX(index, 0), len);
    gboolean mid = i < len && (((guchar)ln[i]) & 0xC0) == 0x80;
    g_strfreev(lines);
    g_free(text);
    return mid;
}

static void step(GString* s) {
    gint what = gtk_side_pick(32);
    g_string_append_printf(s, "op %d", what);
    if (gtk_side_pick(6) == 0) {
        /* the last focused tab changed or forgotten */
        app->last_focused_editor = gtk_side_pick(2) ? some_tab() : NULL;
    }
    if (what <= 3) {
        gchar* name = NULL;
        gchar* path = some_path(&name);
        gchar* p = rel(path);
        g_string_append_printf(s, " open %d %s %s", what, name, p);
        g_free(p);
        if (what == 0) {
            CALL(editor_open_file)(app, name, path);
        } else if (what == 1) {
            CALL(editor_open_text_file)(app, name, path);
        } else if (what == 2) {
            EditorTab* t = CALL(editor_open_dedicated)(gtk_side_pick(20) ? app : NULL, name,
                                                       gtk_side_pick(20) ? path : NULL,
                                                       gtk_side_pick(3) == 0 ? keep_widget : NULL);
            g_string_append_printf(s, " -> %s", tab_name(t));
        } else {
            gint line = gtk_side_pick(6) - 1, index = gtk_side_pick(14) - 2;
            if (mid_char(app, path, line, index)) {
                g_string_append(s, " at mid-character: skipped (the C aborts)");
            } else {
                EditorTab* t = CALL(editor_open_at)(gtk_side_pick(20) ? app : NULL, gtk_side_pick(20) ? path : NULL,
                                                    line, index);
                g_string_append_printf(s, " at %d %d -> %s", line, index, tab_name(t));
            }
        }
        g_free(name);
        g_free(path);
    } else if (what == 4) {
        const gchar* name = BUFFERS[gtk_side_pick(G_N_ELEMENTS(BUFFERS))];
        EditorTab* t = CALL(editor_open_buffer)(gtk_side_pick(20) ? app : NULL, gtk_side_pick(20) ? name : NULL,
                                                gtk_side_pick(4));
        g_string_append_printf(s, " buffer %s -> %s", name, tab_name(t));
    } else if (what == 5) {
        GtkNotebook* nb = some_notebook();
        const gchar* ext = gtk_side_pick(2) ? NULL : gtk_side_pick(2) ? ".md" : ".c";
        EditorTab* t = ext == NULL && gtk_side_pick(2) ? CALL(editor_open_untitled)(app, nb, gtk_side_pick(3))
                                                       : CALL(editor_open_untitled_as)(app, nb, gtk_side_pick(3), ext);
        g_string_append_printf(s, " untitled %s %s -> %s", id_of(GTK_WIDGET(nb)), ext != NULL ? ext : "-",
                               tab_name(t));
    } else if (what == 6) {
        EditorTab* t = some_tab();
        gint d = gtk_side_pick(4);
        g_string_append_printf(s, " split %s %d", tab_name(t), d);
        CALL(editor_split_tab)(gtk_side_pick(20) ? app : NULL, t, d);
    } else if (what == 7) {
        EditorTab* t = some_tab();
        GPtrArray* nbs = editor_get_all_notebooks(app);
        if (t != NULL && nbs->len > 0) {
            GtkNotebook* nb = g_ptr_array_index(nbs, gtk_side_pick(nbs->len));
            EditorTab* v = CALL(editor_add_view)(app, t, nb);
            g_string_append_printf(s, " view %s %s -> %s", tab_name(t), id_of(GTK_WIDGET(nb)), tab_name(v));
        }
        g_ptr_array_unref(nbs);
    } else if (what == 8) {
        EditorTab* t = some_tab();
        gint n = CALL(editor_close_other_views)(gtk_side_pick(20) ? app : NULL, t);
        g_string_append_printf(s, " others %s -> %d", tab_name(t), n);
    } else if (what == 9) {
        gchar* name = NULL;
        gchar* path = some_path(&name);
        EditorTab* t = CALL(editor_find_tab)(gtk_side_pick(20) ? app : NULL, gtk_side_pick(20) ? path : NULL);
        g_string_append_printf(s, " find %s %s", name, tab_name(t));
        g_free(name);
        g_free(path);
    } else if (what == 10) {
        EditorTab* t = some_tab();
        CALL(editor_center_cursor)(t);
        g_string_append_printf(s, " center %s", tab_name(t));
    } else if (what == 11) {
        EditorTab* t = some_tab();
        if (t != NULL && gtk_side_pick(2)) gtk_widget_grab_focus(t->view);
        else if (gtk_side_pick(2)) gtk_widget_grab_focus(keep_widget);
        gtk_side_wait(win, 5);
        EditorTab* cur = CALL(editor_current_tab)(gtk_side_pick(20) ? app : NULL);
        g_string_append_printf(s, " current %s", tab_name(cur));
    } else if (what == 12) {
        GtkNotebook* nb = some_notebook();
        if (nb != NULL && gtk_notebook_get_n_pages(nb) > 0) {
            gint page = gtk_side_pick(gtk_notebook_get_n_pages(nb));
            if (gtk_side_pick(2)) {
                gtk_notebook_set_current_page(nb, page);
            } else {
                CALL(on_editor_switch_page_changed)(nb, gtk_notebook_get_nth_page(nb, page), page,
                                                   gtk_side_pick(20) ? app : NULL);
            }
            g_string_append_printf(s, " switch %s %d", id_of(GTK_WIDGET(nb)), page);
        }
    } else if (what >= 13 && what <= 15) {
        answer = gtk_side_pick(3);
        guint id = g_timeout_add(20, drive, NULL);
        if (what == 13) {
            EditorTab* t = some_tab();
            g_string_append_printf(s, " close %s", tab_name(t));
            CALL(editor_close_tab)(gtk_side_pick(20) ? app : NULL, t);
        } else if (what == 14) {
            gint page = gtk_side_pick(5) - 1;
            g_string_append_printf(s, " close page %d", page);
            CALL(editor_close_page)(gtk_side_pick(20) ? app : NULL, page);
        } else if (gtk_side_pick(2)) {
            g_string_append(s, " close current");
            CALL(editor_close_current)(gtk_side_pick(20) ? app : NULL);
        } else {
            gboolean ok = CALL(editor_confirm_discard_workspace)(app, app->editors);
            g_string_append_printf(s, " confirm ws -> %d", ok);
            EditorTab* t = some_tab();
            /* Without the application a question has no window: nobody
             * could answer it (both sides wait forever) */
            gboolean asks = t != NULL && !t->is_buffer && gtk_text_buffer_get_modified(t->buffer);
            ok = CALL(editor_confirm_discard)(gtk_side_pick(4) || asks ? app : NULL, t);
            g_string_append_printf(s, " confirm %s -> %d", tab_name(t), ok);
        }
        g_source_remove(id);
    } else if (what == 16) {
        if (hidden_editors == NULL && hidden_panel == NULL) {
            GList* editors = app->editors;
            hidden_panel = CALL(editor_detach_tabs)(app);
            hidden_editors = editors;
            g_string_append_printf(s, " detach %s", id_of(hidden_panel));
        } else {
            GList* editors = g_list_concat(app->editors, hidden_editors);
            GtkWidget* panel = hidden_panel;
            hidden_editors = NULL;
            hidden_panel = NULL;
            g_string_append_printf(s, " attach %s", id_of(panel));
            CALL(editor_attach_tabs)(app, editors, panel);
        }
    } else if (what == 17) {
        if (hidden_editors == NULL && hidden_panel == NULL && gtk_side_pick(3) == 0) {
            GList* editors = app->editors;
            CALL(editor_free_tabs)(app, editors, TRUE);
            for (gint i = 0; i < app->num_workspaces; i++) app->workspaces[i].editors = NULL;
            g_string_append(s, " free tabs");
        }
    } else if (what == 18) {
        EditorTab* t = some_tab();
        gint m = gtk_side_pick(4);
        CALL(editor_set_tab_mode)(app, t, m);
        g_string_append_printf(s, " mode %s %d", tab_name(t), m);
    } else if (what == 19) {
        if (gtk_side_pick(2)) {
            gboolean d = gtk_side_pick(2);
            CALL(editor_set_dedicated)(gtk_side_pick(20) ? app : NULL, d);
            g_string_append_printf(s, " dedicated %d", d);
        } else {
            CALL(editor_toggle_dedicated)(gtk_side_pick(20) ? app : NULL);
            g_string_append(s, " toggle dedicated");
        }
    } else if (what == 20) {
        CALL(editor_save_all_buffers)(gtk_side_pick(20) ? app : NULL);
        g_string_append(s, " save buffers");
    } else if (what == 21) {
        EditorTab* cur = editor_current_tab(app);
        if (cur != NULL && cur->path != NULL && gtk_side_pick(4) == 0) {
            /* changed on disk meanwhile (a later mtime) */
            g_file_set_contents(cur->path, "changed on disk\n", -1, NULL);
            GFile* f = g_file_new_for_path(cur->path);
            GFileInfo* info = g_file_info_new();
            GDateTime* dt = g_date_time_new_now_utc();
            GDateTime* later = g_date_time_add_seconds(dt, 30);
            g_file_info_set_modification_date_time(info, later);
            g_file_set_attributes_from_info(f, info, G_FILE_QUERY_INFO_NONE, NULL, NULL);
            g_date_time_unref(later);
            g_date_time_unref(dt);
            g_object_unref(info);
            g_object_unref(f);
        }
        answer = gtk_side_pick(3);
        guint id = g_timeout_add(20, drive, NULL);
        gboolean ok = gtk_side_pick(2) ? CALL(editor_save_current)(app) : CALL(editor_save_current_force)(app);
        g_source_remove(id);
        g_string_append_printf(s, " save %s -> %d", tab_name(cur), ok);
    } else if (what == 22) {
        EditorTab* t = some_tab();
        gint k = gtk_side_pick(4);
        if (k == 0) {
            g_string_append_printf(s, " updates %s %d", tab_name(t), CALL(editor_tab_updates_preview)(t));
        } else if (k == 1) {
            gboolean p = gtk_side_pick(2);
            CALL(editor_set_preview_paused)(gtk_side_pick(20) ? app : NULL, t, p);
            g_string_append_printf(s, " paused %s %d", tab_name(t), p);
        } else if (k == 2) {
            gboolean p = gtk_side_pick(2);
            CALL(editor_set_all_preview_paused)(gtk_side_pick(20) ? app : NULL, p);
            g_string_append_printf(s, " all paused %d", p);
        } else {
            gchar* name = NULL;
            gchar* path = some_path(&name);
            g_string_append_printf(s, " is paused %s %d", name, CALL(editor_preview_paused)(app, path));
            g_free(name);
            g_free(path);
        }
    } else if (what == 23) {
        EditorTab* t = some_tab();
        if (t != NULL) {
            gint k = gtk_side_pick(4);
            gchar* path = k == 0 ? g_strdup(t->path) : k == 1 ? g_build_filename(dir, "out.txt", NULL)
                        : k == 2 ? g_build_filename(dir, "sub/new.txt", NULL)
                                 : g_build_filename(dir, "nodir/x.txt", NULL);
            if (path != NULL) {
                GError* error = NULL;
                gboolean ok = CALL(editor_tab_write)(t, path, gtk_side_pick(2) ? &error : NULL);
                g_string_append_printf(s, " write %s %d -> %d %s", tab_name(t), k, ok, error != NULL ? "error" : "");
                g_clear_error(&error);
                g_free(path);
            }
        }
    } else if (what == 24) {
        CALL(editor_toggle_line_numbers)(gtk_side_pick(20) ? app : NULL, some_tab());
        g_string_append(s, " line numbers");
    } else if (what == 25) {
        EditorTab* t = some_tab();
        static const gchar* const LANGS[] = {"a.py", "b.c", "c.md", "Makefile", "d.unknownext", "", NULL};
        const gchar* name = LANGS[gtk_side_pick(G_N_ELEMENTS(LANGS))];
        if (t != NULL) CALL(editor_apply_language)(t->buffer, name);
        g_string_append_printf(s, " language %s %s", tab_name(t), name != NULL ? name : "(null)");
    } else if (what == 26) {
        EditorTab* t = some_tab();
        if (t != NULL) {
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
            gtk_text_buffer_insert(t->buffer, &it, gtk_side_pick(2) ? "x" : "typed é\n", -1);
            if (gtk_side_pick(3) == 0) gtk_text_buffer_set_modified(t->buffer, FALSE);
            g_string_append_printf(s, " typed %s", tab_name(t));
        }
    } else if (what == 27) {
        EditorTab* t = some_tab();
        if (t != NULL && gtk_side_pick(2)) gtk_text_buffer_set_modified(t->buffer, TRUE);
        /* (no NULL tab: the C crashed, the handler always has one) */
        if (t != NULL) CALL(on_editor_modified_changed)(t->buffer, t);
        g_string_append_printf(s, " modified %s", tab_name(t));
    } else if (what == 28) {
        hook_mode = gtk_side_pick(3);
        CALL(editor_set_open_hook)(hook_mode == 0 ? NULL : open_hook);
        g_string_append_printf(s, " hook %d", hook_mode);
    } else if (what == 29) {
        /* the panels shown or hidden, the dedicated flag changed */
        gint k = gtk_side_pick(3);
        if (k == 0) gtk_widget_set_visible(app->editor_box, !gtk_widget_get_visible(app->editor_box));
        if (k == 1) gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        if (k == 2) app->editor_dedicated = !app->editor_dedicated;
        g_string_append_printf(s, " panels %d", k);
    } else if (what == 30) {
        /* a buffer tab's file contents opened directly */
        gchar* name = NULL;
        gchar* path = some_path(&name);
        gchar* contents = NULL;
        gsize len = 0;
        if (g_file_get_contents(path, &contents, &len, NULL) && len < 100000) {
            CALL(editor_open_contents)(app, name, path, contents, len);
            g_string_append_printf(s, " contents %s", name);
        } else {
            g_free(contents);
        }
        g_free(name);
        g_free(path);
    } else {
        app->switching_ws = !app->switching_ws;
        g_string_append_printf(s, " switching %d", app->switching_ws);
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    dir = g_build_filename(gtk_side_dir, C ? "side-c" : "side-rust", NULL);
    cfgdir = g_build_filename(g_get_user_config_dir(), C ? "side-c" : "side-rust", NULL);
    g_mkdir_with_parents(dir, 0755);
    g_chdir(dir);
    for (guint round = 0; round < rounds; round++) {
        world_new(round);
        GString* s = g_string_new(NULL);
        gint steps = 6 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            app->file_dirty = gtk_side_pick(2);
            step(s);
            /* the file monitors of the preview (monitor_file()) stopped: a
             * change they see later would set file_dirty at any time */
            fs_watch_free(app);
            gtk_side_settle(win);
            state_dump(s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        world_free();
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor", run);
}
