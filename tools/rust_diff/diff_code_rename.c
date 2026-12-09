/* Differential test of code_rename: the C of HEAD (c_ prefix) and the Rust
 * port, side by side on the same random sequences.
 *
 * A tab of a source file (C, Python, text) with random text and cursor in
 * a window with the dialog overlay; the language server is a fake:
 * code_intel_supports_rename(), code_intel_utf8_positions(),
 * code_intel_prepare_rename() (refused, or kept and answered at a later
 * step: invalid, a placeholder, a range on one line or not) and
 * code_intel_rename() (refused, or kept and answered with no edit, an
 * empty one or files) wrapped, as is code_edits_apply() (its done called
 * at once or at a later step); an answer of a closed tab is dropped, as
 * code_intel does. Steps (mostly the next one of a rename running): start a rename (with or without a message
 * callback), the answers, the dialog's entry typed, Enter, a response,
 * the tab closed or reopened, the cursor moved. Compared after each step:
 * the dialog's widget tree, the calls of the fakes, the messages, the
 * notice and the events emitted.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_supports_rename
 *   -Wl,--wrap=code_intel_utf8_positions -Wl,--wrap=code_intel_prepare_rename
 *   -Wl,--wrap=code_intel_rename -Wl,--wrap=code_edits_apply"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_rename.h"
#include "code/code_edits.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

void c_code_rename_start(AppData* app, EditorTab* tab, CodeNavMessageFunc message);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean supports;
static gint prepare_mode; /* 0 refused, 1 kept */
static gint rename_mode;  /* 0 refused, 1 kept */
static gint apply_mode;   /* 0 done at once, 1 later */

static CodeIntelPrepareRenameFunc prepare_func;
static gpointer prepare_data;
static EditorTab* prepare_tab;
static CodeIntelWorkspaceEditFunc rename_func;
static gpointer rename_data;
static EditorTab* rename_tab;
static CodeEditsDoneFunc done_func;
static gpointer done_data;

gboolean __wrap_code_intel_supports_rename(AppData* app, EditorTab* tab);
gboolean __wrap_code_intel_supports_rename(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[supports %d]", supports);
    return supports;
}

static gboolean utf8;
gboolean __wrap_code_intel_utf8_positions(AppData* app, EditorTab* tab);
gboolean __wrap_code_intel_utf8_positions(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return utf8;
}

gboolean __wrap_code_intel_prepare_rename(AppData* app, EditorTab* tab, gint line, gint index,
                                          CodeIntelPrepareRenameFunc func, gpointer data);
gboolean __wrap_code_intel_prepare_rename(AppData* app, EditorTab* tab, gint line, gint index,
                                          CodeIntelPrepareRenameFunc func, gpointer data) {
    (void)app;
    g_string_append_printf(events, "[prepare %d:%d mode %d]", line, index, prepare_mode);
    if (prepare_mode == 0) return FALSE;
    prepare_func = func;
    prepare_data = data;
    prepare_tab = tab;
    return TRUE;
}

gboolean __wrap_code_intel_rename(AppData* app, EditorTab* tab, gint line, gint index, const gchar* new_name,
                                  CodeIntelWorkspaceEditFunc func, gpointer data);
gboolean __wrap_code_intel_rename(AppData* app, EditorTab* tab, gint line, gint index, const gchar* new_name,
                                  CodeIntelWorkspaceEditFunc func, gpointer data) {
    (void)app;
    g_string_append_printf(events, "[rename %d:%d to '%s' mode %d]", line, index, new_name, rename_mode);
    if (rename_mode == 0) return FALSE;
    rename_func = func;
    rename_data = data;
    rename_tab = tab;
    return TRUE;
}

void __wrap_code_edits_apply(AppData* app, const LspWorkspaceEdit* edit, gboolean u, CodeEditsDoneFunc done,
                             gpointer data);
void __wrap_code_edits_apply(AppData* app, const LspWorkspaceEdit* edit, gboolean u, CodeEditsDoneFunc done,
                             gpointer data) {
    g_string_append_printf(events, "[apply %u files utf8 %d mode %d]", edit->files->len, u, apply_mode);
    if (apply_mode == 0) {
        if (done != NULL) done(app, gtk_side_pick(9), gtk_side_pick(4), gtk_side_pick(2) == 0 ? 1 + gtk_side_pick(2) : 0, data);
        return;
    }
    done_func = done;
    done_data = data;
}

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(events, "[message %s: %s]", tab != NULL ? tab->name : "(null)", message);
}

static void on_files_changed(AppData* app) {
    (void)app;
    g_string_append(events, "[files changed]");
}

static void on_status_changed(AppData* app) {
    (void)app;
    g_string_append(events, "[status changed]");
}

typedef struct {
    GtkWidget* win;
    AppData* app;
    EditorTab* tab;
} World;

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    guint serial = 0;
    const gchar* notice = app_notice_get(w->app, NULL, &serial);
    g_string_append_printf(s, "open %d notice %s (%u) pending prepare %d rename %d done %d\n",
                           app_dialog_is_open(GTK_WINDOW(w->win)), notice != NULL ? notice : "-", serial,
                           prepare_func != NULL, rename_func != NULL, done_func != NULL);
    GtkWidget* d = dialog_of(w);
    if (d != NULL) {
        gchar* dump = widget_dump(d);
        g_string_append(s, dump);
        g_free(dump);
        GtkWidget* entry = find_type(d, GTK_TYPE_ENTRY);
        if (entry != NULL) {
            gint a = 0, b = 0;
            gtk_editable_get_selection_bounds(GTK_EDITABLE(entry), &a, &b);
            GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(w->win));
            gboolean in_entry = focus != NULL && (focus == entry || gtk_widget_is_ancestor(focus, entry));
            g_string_append_printf(s, "entry '%s' selection %d-%d focus %d\n",
                                   gtk_editable_get_text(GTK_EDITABLE(entry)), a, b, in_entry);
        }
    }
    return g_string_free(s, FALSE);
}

static const gchar* const C_TEXTS[] = {
    "int count(struct node* n) {\n    return n->value + other_count(n);\n}\n",
    "#define MAX 3\nstatic int é_var = MAX;\n  \nvoid f(void) { g(); }\n",
    "x\n\n_private ident2 3abc\n",
};
static const gchar* const PY_TEXTS[] = {"class Tool:\n    def run(self):\n        return self.helper()\n"};
static const gchar* const NAMES[] = {"main.c", "main.c", "tool.py", "notes.txt", "lib.h",
                                     "main.c", "lib.h",  "main.c",  "tool.py",   "main.c"};
static const gchar* const PLACEHOLDERS[] = {NULL, "", "count", "é_var", "<b>x</b>"};
static const gchar* const TYPED[] = {"", "  ", "renamed", "count", " total ", "é2", "a b"};

static gboolean is_word_char(gunichar c, gpointer data) {
    (void)data;
    return g_unichar_isalnum(c) || c == '_';
}

static void place_cursor(EditorTab* tab) {
    GtkTextIter it;
    gint lines = gtk_text_buffer_get_line_count(tab->buffer);
    gtk_text_buffer_get_iter_at_line(tab->buffer, &it, gtk_side_pick(lines));
    gint chars = gtk_text_iter_get_chars_in_line(&it);
    gtk_text_iter_set_line_offset(&it, chars > 0 ? gtk_side_pick(chars) : 0);
    if (gtk_side_pick(4) != 0 && !is_word_char(gtk_text_iter_get_char(&it), NULL)) {
        if (!gtk_text_iter_forward_find_char(&it, is_word_char, NULL, NULL)) gtk_text_buffer_get_start_iter(tab->buffer, &it);
    }
    gtk_text_buffer_place_cursor(tab->buffer, &it);
}

static LspWorkspaceEdit* make_edit(void) {
    gint what = gtk_side_pick(6);
    if (what == 0) return NULL;
    LspWorkspaceEdit* e = g_new0(LspWorkspaceEdit, 1);
    if (what == 1) return e; /* files NULL */
    e->files = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_file_edits_free);
    gint n = what == 2 ? 0 : 1 + gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        LspFileEdits* fe = g_new0(LspFileEdits, 1);
        fe->path = g_strdup_printf("/p/f%d.c", i);
        fe->edits = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
        g_ptr_array_add(e->files, fe);
    }
    return e;
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files_changed);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status_changed);
        EditorTab* tab = w.tab = g_new0(EditorTab, 1);
        gint k = gtk_side_pick(G_N_ELEMENTS(NAMES));
        tab->path = g_strdup_printf("/p/%s", NAMES[k]);
        tab->name = g_strdup(NAMES[k]);
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer, g_str_has_suffix(NAMES[k], ".py") ? GTK_SIDE_SOME(PY_TEXTS) : GTK_SIDE_SOME(C_TEXTS), -1);
        place_cursor(tab);
        app->editors = g_list_append(NULL, tab);
        supports = gtk_side_pick(10) != 0;
        utf8 = gtk_side_pick(2);
        prepare_mode = gtk_side_pick(3) != 0;
        rename_mode = gtk_side_pick(8) != 0;
        apply_mode = gtk_side_pick(2);
        prepare_func = NULL;
        rename_func = NULL;
        done_func = NULL;
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 800, 600);
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(gtk_label_new("editor")));
        if (gtk_side_pick(15) != 0) app->window = GTK_WINDOW(w.win);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            GtkWidget* d = dialog_of(&w);
            GtkWidget* entry = find_type(d, GTK_TYPE_ENTRY);
            gint what = gtk_side_pick(11);
            /* Mostly the next step of a rename, so that renames get through */
            if (gtk_side_pick(3) != 0) {
                if (done_func != NULL) what = 6;
                else if (rename_func != NULL) what = 5;
                else if (d != NULL) what = gtk_side_pick(3) == 0 ? 3 : 4;
                else if (prepare_func != NULL) what = 2;
            }
            /* Steps with nothing to act on start something instead */
            if (what == 2 && prepare_func == NULL) what = 0;
            if ((what == 5 && rename_func == NULL) || (what == 6 && done_func == NULL)) what = d != NULL ? 4 : 0;
            if (d == NULL && (what == 3 || what == 4)) what = 0;
            switch (what) {
            case 0: case 1: {
                gboolean with_message = gtk_side_pick(5) != 0;
                g_string_append_printf(s, "start message %d", with_message);
                CALL(code_rename_start)(gtk_side_pick(20) == 0 ? NULL : app, tab, with_message ? on_message : NULL);
                break;
            }
            case 2: {
                g_string_append_printf(s, "prepare answer %d", prepare_func != NULL);
                if (prepare_func == NULL) break;
                CodeIntelPrepareRenameFunc f = prepare_func;
                prepare_func = NULL;
                if (g_list_find(app->editors, prepare_tab) == NULL) {
                    g_string_append(s, " dropped");
                    break;
                }
                gboolean ok = gtk_side_pick(5) != 0;
                const gchar* ph = GTK_SIDE_SOME(PLACEHOLDERS);
                gint sl = gtk_side_pick(5) - 1, sc = gtk_side_pick(14), el = gtk_side_pick(3) == 0 ? sl + 1 : sl,
                     ec = sc + gtk_side_pick(40) - 3;
                if (gtk_side_pick(2) == 0) { /* on the cursor's line, up to its end or just past it */
                    GtkTextIter it, eol;
                    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
                    sl = el = gtk_text_iter_get_line(&it);
                    if (gtk_side_pick(4) == 0) el++; /* over two lines */
                    eol = it;
                    if (!gtk_text_iter_ends_line(&eol)) gtk_text_iter_forward_to_line_end(&eol);
                    gint len = gtk_text_iter_get_line_index(&eol);
                    sc = gtk_side_pick(len + 1);
                    ec = gtk_side_pick(3) == 0 ? len + gtk_side_pick(2) : sc + gtk_side_pick(len - sc + 1);
                }
                g_string_append_printf(s, " ok %d '%s' %d:%d-%d:%d", ok, ph != NULL ? ph : "(null)", sl, sc, el, ec);
                f(app, prepare_tab, ok, ph, sl, sc, el, ec, prepare_data);
                break;
            }
            case 3: {
                const gchar* t = GTK_SIDE_SOME(TYPED);
                g_string_append_printf(s, "type '%s'", t);
                gtk_editable_set_text(GTK_EDITABLE(entry), t);
                break;
            }
            case 4: {
                gint how = gtk_side_pick(3) != 0 ? gtk_side_pick(2) : 2 + gtk_side_pick(2);
                g_string_append_printf(s, "submit %d", how);
                if (how == 0) g_signal_emit_by_name(entry, "activate");
                else if (how == 1) app_dialog_response(APP_DIALOG(d), 1);
                else if (how == 2) app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
                else app_dialog_dismiss_top(GTK_WINDOW(w.win));
                break;
            }
            case 5: {
                g_string_append_printf(s, "rename answer %d", rename_func != NULL);
                if (rename_func == NULL) break;
                CodeIntelWorkspaceEditFunc f = rename_func;
                rename_func = NULL;
                if (g_list_find(app->editors, rename_tab) == NULL) {
                    g_string_append(s, " dropped");
                    break;
                }
                LspWorkspaceEdit* e = make_edit();
                g_string_append_printf(s, " %d", e == NULL ? -1 : e->files == NULL ? -2 : (gint)e->files->len);
                f(app, rename_tab, e, rename_data);
                lsp_workspace_edit_free(e);
                break;
            }
            case 6: {
                g_string_append_printf(s, "edits done %d", done_func != NULL);
                if (done_func == NULL) break;
                CodeEditsDoneFunc f = done_func;
                done_func = NULL;
                f(app, gtk_side_pick(9), gtk_side_pick(4), gtk_side_pick(2) == 0 ? 1 + gtk_side_pick(2) : 0, done_data);
                break;
            }
            case 7:
                if (g_list_find(app->editors, tab) != NULL) {
                    app->editors = g_list_remove(app->editors, tab);
                    g_string_append(s, "close tab");
                } else {
                    app->editors = g_list_append(app->editors, tab);
                    g_string_append(s, "open tab");
                }
                break;
            case 8:
                place_cursor(tab);
                g_string_append(s, "cursor");
                break;
            case 9:
                supports = gtk_side_pick(5) != 0;
                prepare_mode = gtk_side_pick(3) != 0;
                rename_mode = gtk_side_pick(4) != 0;
                apply_mode = gtk_side_pick(2);
                g_string_append_printf(s, "server %d %d %d %d", supports, prepare_mode, rename_mode, apply_mode);
                break;
            default:
                g_string_append(s, "idle");
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_append_printf(s, "events %s\n", events->str);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        /* What is left: a dialog closed; requests dropped (their context leaks, as in code_intel) */
        app_dialog_dismiss_top(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 30);
        prepare_func = NULL;
        rename_func = NULL;
        if (done_func != NULL) { /* the edits end */
            CodeEditsDoneFunc f = done_func;
            done_func = NULL;
            f(app, 0, 0, 0, done_data);
        }
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_list_free(app->editors);
        app->editors = NULL;
        app_notice(app, NULL, FALSE);
        g_object_unref(tab->buffer);
        g_free(tab->path);
        g_free(tab->name);
        g_free(tab);
        /* app is kept: a notice timer may still read it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_rename", run);
}
