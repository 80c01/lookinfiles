/* Differential test of editor_info (tools/rust_difftest.sh
 * src/editor/editor_info.c), on the frame of gtk_side.h.
 *
 * Each side makes its own files: a git repository (.git/HEAD naming a
 * branch, or detached), a file below it, the app's base folder outside a
 * repository, a file under HOME, a file elsewhere. Each round: up to three
 * editor tabs (a view on a buffer, a GtkSourceBuffer with or without a
 * language when built with GtkSourceView) on those files, or buffers
 * ("*dungeon*", "*scratch*"), names with and without an extension, in
 * Notepad, Vim, Emacs or Org-mode. Random steps: editor_info_get() (NULL
 * app, tab or view too) then editor_info_clear(); editor_info_forget(); a
 * tab's path or name changed; the repository's branch changed;
 * diagnostics stored for a file (the real code_diag, Rust on both sides);
 * editor_info_update_line_diag() on a label (NULL target, tab or shown
 * too; clear text NULL or set); editor_info_clear_diag_classes().
 * code_intel_server_status() is a fake (wrapped, still C) answering a
 * server label with counts, or NULL. Compared after each step: every
 * field of the info, the label (text, classes, tooltip), *shown, the
 * calls of the fake; the side's folder masked. Every message logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_server_status"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_info.h"
#include "code/code_diag.h"
#include "code/lsp_protocol.h"
#include "gtk_side.h"
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif

void c_editor_info_get(AppData* app, EditorTab* tab, EditorInfo* info);
void c_editor_info_clear(EditorInfo* info);
void c_editor_info_forget(EditorTab* tab);
void c_editor_info_clear_diag_classes(GtkWidget* label);
void c_editor_info_update_line_diag(AppData* app, EditorTab* tab, GtkWidget* target, const gchar* clear_text,
                                    gint line_zero, gboolean* shown);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* side_dir;
static gchar* home;
static gint server_mode;

gchar* __wrap_code_intel_server_status(AppData* app, EditorTab* tab, guint* errors, guint* warnings);
gchar* __wrap_code_intel_server_status(AppData* app, EditorTab* tab, guint* errors, guint* warnings) {
    (void)app;
    g_string_append_printf(events, "[status %s]", tab && tab->name ? tab->name : "(null)");
    if (server_mode == 0) return NULL;
    *errors = (guint)server_mode;
    *warnings = (guint)server_mode * 2;
    return g_strdup_printf("server-%d", server_mode);
}

static gchar* mask(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, side_dir, -1);
    gchar* a = g_strjoinv("<side>", parts);
    g_strfreev(parts);
    parts = g_strsplit(a, home, -1);
    gchar* b = g_strjoinv("<home>", parts);
    g_strfreev(parts);
    g_free(a);
    /* Below HOME the path is shown from "~/" */
    gchar* tilde = g_strdup_printf("~/side%d", gtk_side_me);
    parts = g_strsplit(b, tilde, -1);
    gchar* c = g_strjoinv("~/<side>", parts);
    g_strfreev(parts);
    g_free(tilde);
    g_free(b);
    return c;
}

static void put(GString* s, const gchar* key, const gchar* value) {
    gchar* m = mask(value);
    g_string_append_printf(s, " %s=%s", key, m);
    g_free(m);
}

static void write_file(const gchar* path, const gchar* text) {
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0755);
    g_free(dir);
    g_file_set_contents(path, text, -1, NULL);
}

static const gchar* const BRANCHES[] = {"ref: refs/heads/main\n", "ref: refs/heads/feature/x\n",
                                         "0123456789abcdef0123456789abcdef01234567\n", "ref: refs/heads/\n", ""};

static gchar* paths[6];
static GtkWidget* label;

static void label_state(GString* s) {
    const gchar* tip = gtk_widget_get_tooltip_text(label);
    g_string_append_printf(s, " label[%s] err %d warn %d info %d vimerr %d tip[%s]", gtk_label_get_text(GTK_LABEL(label)),
                           gtk_widget_has_css_class(label, "editor-diag-error"),
                           gtk_widget_has_css_class(label, "editor-diag-warning"),
                           gtk_widget_has_css_class(label, "editor-diag-info"),
                           gtk_widget_has_css_class(label, "vim-message-error"), tip ? tip : "(null)");
}

static GtkTextBuffer* new_buffer(void) {
#ifdef HAVE_GSV
    if (gtk_side_pick(2)) {
        static const gchar* const LANGS[] = {"c", "python", "markdown", "nonexistent"};
        GtkSourceLanguage* lang = gtk_source_language_manager_get_language(gtk_source_language_manager_get_default(),
                                                                           GTK_SIDE_SOME(LANGS));
        GtkSourceBuffer* b = gtk_source_buffer_new(NULL);
        if (lang != NULL) gtk_source_buffer_set_language(b, lang);
        return GTK_TEXT_BUFFER(b);
    }
#endif
    return gtk_text_buffer_new(NULL);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    side_dir = g_strdup_printf("%s/dir%d", gtk_side_dir, gtk_side_me);
    home = g_strdup_printf("%s/side%d", g_get_home_dir(), gtk_side_me);
    paths[0] = g_strdup_printf("%s/repo/src/main.c", side_dir);
    paths[1] = g_strdup_printf("%s/repo/README", side_dir);
    paths[2] = g_strdup_printf("%s/base/tool.py", side_dir);
    paths[3] = g_strdup_printf("%s/notes/todo.org", home);
    paths[4] = g_strdup_printf("%s/elsewhere/x.MD", side_dir);
    paths[5] = g_strdup_printf("%s/repo", side_dir);
    for (gint i = 0; i < 5; i++) write_file(paths[i], "int x;\nline two\nline three\n");
    gchar* head = g_strdup_printf("%s/repo/.git/HEAD", side_dir);
    write_file(head, BRANCHES[0]);
    gchar* base = g_strdup_printf("%s/base/", side_dir);
    label = gtk_label_new("start");
    g_object_ref_sink(label);
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        app->base_dir = g_strdup(gtk_side_pick(4) == 0 ? "/" : base);
        app->code_diag = NULL;
        EditorTab tabs[3] = {{0}};
        gint n = 1 + gtk_side_pick(3);
        for (gint i = 0; i < n; i++) {
            EditorTab* t = &tabs[i];
            t->app = app;
            gint kind = gtk_side_pick(8);
            if (kind < 5) {
                t->path = g_strdup(paths[kind]);
                t->name = g_path_get_basename(paths[kind]);
            } else {
                t->is_buffer = TRUE;
                t->name = g_strdup(kind == 5 ? "*dungeon*" : kind == 6 ? "*scratch*" : "noext");
                if (gtk_side_pick(3) == 0) t->path = g_strdup(paths[gtk_side_pick(5)]);
            }
            t->mode = gtk_side_pick(4);
            t->buffer = new_buffer();
            gtk_text_buffer_set_text(t->buffer, "int x;\nline two\nline three\n", -1);
            t->view = gtk_text_view_new_with_buffer(t->buffer);
            g_object_ref_sink(t->view);
        }
        gint steps = 4 + gtk_side_pick(12);
        GString* s = g_string_new(NULL);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(11);
            gint k = gtk_side_pick(n);
            EditorTab* t = &tabs[k];
            g_string_append_printf(s, "step %d tab %d mode %d:", what, k, t->mode);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                server_mode = gtk_side_pick(3);
                EditorInfo info;
                memset(&info, 0x5a, sizeof info);
                gint null = gtk_side_pick(12);
                GtkWidget* view = t->view;
                if (null == 2) t->view = NULL;
                CALL(editor_info_get)(null == 0 ? NULL : app, null == 1 ? NULL : t, &info);
                t->view = view;
                g_string_append_printf(s, " get null %d", null);
                put(s, "branch", info.branch);
                put(s, "relpath", info.relpath);
                put(s, "language", info.language);
                put(s, "id", info.language_id);
                put(s, "backend", info.backend);
                g_string_append_printf(s, " server %d errors %u warnings %u", info.server, info.errors, info.warnings);
                CALL(editor_info_clear)(&info);
                g_string_append_printf(s, " cleared %d", info.branch == NULL && info.relpath == NULL && info.language == NULL &&
                                                             info.language_id == NULL && info.backend == NULL &&
                                                             info.server == 0 && info.errors == 0 && info.warnings == 0);
                break;
            }
            case 3: { /* the branch changed (at times), forgotten, read again */
                if (gtk_side_pick(2)) write_file(head, GTK_SIDE_SOME(BRANCHES));
                CALL(editor_info_forget)(gtk_side_pick(8) == 0 ? NULL : t);
                g_string_append(s, " forget");
                EditorInfo info;
                CALL(editor_info_get)(app, t, &info);
                put(s, "branch", info.branch);
                put(s, "relpath", info.relpath);
                CALL(editor_info_clear)(&info);
                break;
            }
            case 4: { /* renamed */
                gint p = gtk_side_pick(6);
                g_free(t->path);
                t->path = p == 5 ? NULL : g_strdup(paths[p]);
                if (gtk_side_pick(2)) {
                    g_free(t->name);
                    t->name = p == 5 ? NULL : g_path_get_basename(paths[p]);
                }
                g_string_append_printf(s, " path %d", p);
                break;
            }
            case 5:
                write_file(head, GTK_SIDE_SOME(BRANCHES));
                g_string_append(s, " branch changed");
                break;
            case 6: { /* diagnostics */
                gint p = gtk_side_pick(5);
                GPtrArray* diags = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
                gint nd = gtk_side_pick(4);
                for (gint j = 0; j < nd; j++) {
                    LspDiagnostic* d = g_new0(LspDiagnostic, 1);
                    d->line = gtk_side_pick(3);
                    d->end_line = d->line + gtk_side_pick(2);
                    d->column = gtk_side_pick(5);
                    d->end_column = d->column + 1;
                    d->severity = 1 + gtk_side_pick(4);
                    d->message = g_strdup_printf("problem %d\nsecond line", j);
                    d->source = gtk_side_pick(2) ? g_strdup("clang") : NULL;
                    g_ptr_array_add(diags, d);
                }
                gchar* canon = g_canonicalize_filename(paths[p], NULL);
                code_diag_store(app, canon, NULL, diags);
                g_free(canon);
                g_string_append_printf(s, " diags %d on %d", nd, p);
                break;
            }
            case 7:
            case 8:
            case 9: {
                gboolean shown = gtk_side_pick(2);
                gint null = gtk_side_pick(15);
                const gchar* clear = gtk_side_pick(3) == 0 ? NULL : "clear text";
                gint line = gtk_side_pick(5) - 1;
                if (gtk_side_pick(4) == 0) gtk_widget_add_css_class(label, "vim-message-error");
                if (gtk_side_pick(2)) t->mode = gtk_side_pick(4);
                g_string_append_printf(s, " mode %d", t->mode);
                if (t->path != NULL && gtk_side_pick(2) == 0) { /* most of the time a diagnostic there */
                    GPtrArray* diags = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
                    LspDiagnostic* d = g_new0(LspDiagnostic, 1);
                    d->line = d->end_line = MAX(line, 0);
                    d->end_column = 1;
                    d->severity = 1 + gtk_side_pick(4);
                    d->message = g_strdup_printf("near %d", d->severity);
                    g_ptr_array_add(diags, d);
                    gchar* canon = g_canonicalize_filename(t->path, NULL);
                    code_diag_store(app, canon, NULL, diags);
                    g_free(canon);
                    g_string_append_printf(s, " stored %d", d->severity);
                }
                CALL(editor_info_update_line_diag)(app, null == 0 ? NULL : t, null == 1 ? NULL : label, clear, line,
                                                   null == 2 ? NULL : &shown);
                g_string_append_printf(s, " line diag %d null %d clear %s shown %d", line, null, clear ? clear : "(null)",
                                       shown);
                break;
            }
            default:
                CALL(editor_info_clear_diag_classes)(gtk_side_pick(5) == 0 ? NULL : label);
                g_string_append(s, " clear classes");
                break;
            }
            label_state(s);
            g_string_append_printf(s, " %s", events->str);
            g_string_truncate(events, 0);
            gchar* l = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(l, s->str);
            g_free(l);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        code_diag_shutdown(app);
        for (gint i = 0; i < n; i++) {
            g_object_unref(tabs[i].view);
            g_object_unref(tabs[i].buffer);
            g_free(tabs[i].path);
            g_free(tabs[i].name);
        }
        g_free(app->base_dir);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_info", run);
}
