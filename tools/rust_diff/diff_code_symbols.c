/* Differential test of code_symbols (tools/rust_difftest.sh
 * src/code/code_symbols.c), on the frame of gtk_side.h, linked with
 * -Wl,--wrap= of code_outline_collect and code_nav_jump: the outline is
 * the harness's (random entries: kinds, details, containers, declarations,
 * Markdown headings; or none), given at once or never; the jumps recorded.
 *
 * Each round: a window with the dialog overlay, an editor tab (a C, Python,
 * Markdown, LaTeX, text or unknown file; its buffer some lines long, the
 * cursor on a random line; sometimes no buffer). Random steps: the picker
 * shown (code_symbols_show(), with or without a message function, also
 * with NULL arguments and while a dialog is open), a filter typed (the
 * search delay waited for), keys on the entry (Alt+K, Alt+Shift+K, Down,
 * Up, Page Down / Up, Escape, a letter), Enter in the entry, a row
 * activated, the kind drop-down set, the dialog's buttons (Go To, Cancel),
 * the cursor moved. Compared after each step: the dialog's widget tree
 * (title, entry, drop-down rows with their counts, list rows with their
 * markup, the note), the rows of the list and the row selected, the
 * jumps and the messages, whether a dialog is open; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_symbols.h"
#include "code/code_outline.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

void c_code_symbols_show(AppData* app, EditorTab* tab, CodeNavMessageFunc message);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gint outline_mode; /* 0 entries, 1 none, 2 never answered */

static const gchar* const NAMES[] = {"main", "Main", "parse_args", "PARSE", "ü_name", "x", "do<b>it", "a&b",
                                     "init", "initialize", "MAX_LEN", "Node", "node_free", "étoile", "Intro"};
static const gchar* const DETAILS[] = {NULL, "int (int, char**)", "", "struct", "<T>", "void"};
static const gchar* const CONTAINERS[] = {NULL, NULL, "Node", "ns::inner", "<anon>"};

void __real_code_outline_collect(AppData* app, EditorTab* tab, GCancellable* cancellable, CodeOutlineFunc func,
                                 gpointer data, GDestroyNotify destroy);
void __wrap_code_outline_collect(AppData* app, EditorTab* tab, GCancellable* cancellable, CodeOutlineFunc func,
                                 gpointer data, GDestroyNotify destroy);
void __wrap_code_outline_collect(AppData* app, EditorTab* tab, GCancellable* cancellable, CodeOutlineFunc func,
                                 gpointer data, GDestroyNotify destroy) {
    (void)cancellable;
    g_string_append_printf(events, "[collect %d]", outline_mode);
    if (outline_mode == 2) {
        if (destroy != NULL) destroy(data);
        return;
    }
    GPtrArray* entries = code_outline_entries_new();
    if (outline_mode == 0) {
        gint n = 1 + gtk_side_pick(gtk_side_pick(2) == 0 ? 60 : 12);
        gboolean headings = gtk_side_pick(4) == 0;
        for (gint i = 0; i < n; i++) {
            CodeOutlineEntry* e = code_outline_entry_new(GTK_SIDE_SOME(NAMES), GTK_SIDE_SOME(DETAILS),
                                                         GTK_SIDE_SOME(CONTAINERS), gtk_side_pick(CODE_SYM_N_KINDS),
                                                         gtk_side_pick(40), gtk_side_pick(10));
            if (headings || gtk_side_pick(8) == 0) e->level = 1 + gtk_side_pick(3);
            e->declaration = gtk_side_pick(6) == 0;
            g_ptr_array_add(entries, e);
        }
        code_outline_sort(entries);
    }
    func(app, tab, entries, gtk_side_pick(2) ? "built-in scanner" : "clangd", data);
    g_ptr_array_unref(entries);
    if (destroy != NULL) destroy(data);
}

EditorTab* __wrap_code_nav_jump(AppData* app, EditorTab* from, const gchar* path, gint line, gint index);
EditorTab* __wrap_code_nav_jump(AppData* app, EditorTab* from, const gchar* path, gint line, gint index) {
    (void)app;
    g_string_append_printf(events, "[jump from %s to %s:%d:%d]", from != NULL ? from->name : "(null)", path, line,
                           index);
    return from;
}

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(events, "[message %s: %s]", tab != NULL ? tab->name : "(null)", message);
}

typedef struct {
    GtkWidget* win;
    AppData* app;
    EditorTab* tab;
} World;

static void drop_debug_log(void) {
    static GRegex* debug;
    if (debug == NULL) debug = g_regex_new("\\[log 128 [^\\]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(debug, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    if (GTK_IS_DROP_DOWN(root)) return NULL; /* not the rows of its popover */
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
    GtkWidget* d = dialog_of(w);
    g_string_append_printf(s, "open %d events %s\n", app_dialog_is_open(GTK_WINDOW(w->win)), events->str);
    if (d != NULL) {
        gchar* dump = widget_dump(d);
        g_string_append(s, dump);
        g_free(dump);
        GtkWidget* list = find_type(d, GTK_TYPE_LIST_VIEW);
        GtkSelectionModel* m = list != NULL ? gtk_list_view_get_model(GTK_LIST_VIEW(list)) : NULL;
        if (m != NULL) {
            g_string_append_printf(s, "rows %u selected %u\n", g_list_model_get_n_items(G_LIST_MODEL(m)),
                                   gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)));
        }
        GtkWidget* drop = find_type(d, GTK_TYPE_DROP_DOWN);
        if (drop != NULL) g_string_append_printf(s, "kind %u\n", gtk_drop_down_get_selected(GTK_DROP_DOWN(drop)));
    }
    return g_string_free(s, FALSE);
}

static gboolean key(GtkWidget* entry, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(entry);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
            g_object_unref(c);
            break;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static const gchar* const FILES[] = {"/proj/main.c", "/proj/tool.py", "/proj/README.md", "/proj/paper.tex",
                                     "/proj/notes.txt", "/proj/Makefile", "/proj/data.xyz", "/proj/lib.rs"};
static const gchar* const QUERIES[] = {"", "", "", "", "m", "main", "MAIN", "init", "zz", "é", "<", "&", "node", "_", "a"};
static const guint KEYS[] = {GDK_KEY_k, GDK_KEY_K, GDK_KEY_Down, GDK_KEY_Up, GDK_KEY_Page_Down, GDK_KEY_Page_Up,
                             GDK_KEY_KP_Down, GDK_KEY_KP_Up, GDK_KEY_KP_Page_Down, GDK_KEY_KP_Page_Up, GDK_KEY_Escape,
                             GDK_KEY_a, GDK_KEY_Down, GDK_KEY_Page_Down};

static void run(guint rounds) {
    events = g_string_new(NULL);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        EditorTab* tab = w.tab = g_new0(EditorTab, 1);
        tab->path = g_strdup(GTK_SIDE_SOME(FILES));
        tab->name = g_path_get_basename(tab->path);
        if (gtk_side_pick(10) != 0) {
            tab->buffer = gtk_text_buffer_new(NULL);
            GString* text = g_string_new(NULL);
            gint lines = gtk_side_pick(50);
            for (gint i = 0; i < lines; i++) g_string_append_printf(text, "line %d\n", i);
            gtk_text_buffer_set_text(tab->buffer, text->str, -1);
            g_string_free(text, TRUE);
        }
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 700);
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(gtk_label_new("editor")));
        app->window = GTK_WINDOW(w.win);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 4 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            GtkWidget* d = dialog_of(&w);
            GtkWidget* entry = find_type(d, GTK_TYPE_SEARCH_ENTRY);
            gint what = d == NULL ? (gtk_side_pick(4) == 0 ? 9 : 0) : gtk_side_pick(14);
            if (what >= 10) what = 4; /* keys more often */
            switch (what) {
            case 0:
                outline_mode = gtk_side_pick(8) == 0 ? 1 + gtk_side_pick(2) : 0;
                g_string_append_printf(s, "show %d", outline_mode);
                CALL(code_symbols_show)(app, tab, gtk_side_pick(4) == 0 ? NULL : on_message);
                CALL(code_symbols_show)(NULL, tab, on_message);
                CALL(code_symbols_show)(app, NULL, on_message);
                break;
            case 1:
            case 2: {
                const gchar* q = GTK_SIDE_SOME(QUERIES);
                g_string_append_printf(s, "query '%s'", q);
                gtk_editable_set_text(GTK_EDITABLE(entry), q);
                gtk_side_wait(w.win, 200); /* the search delay */
                break;
            }
            case 3: {
                g_string_append(s, "enter");
                g_signal_emit_by_name(entry, "activate");
                break;
            }
            case 4:
            case 5: {
                if (gtk_side_pick(3) == 0) { /* from the top: pages move inside long lists */
                    GtkWidget* list = find_type(d, GTK_TYPE_LIST_VIEW);
                    GtkSingleSelection* m = GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
                    g_string_append(s, "top; ");
                    if (g_list_model_get_n_items(G_LIST_MODEL(m)) > 0) gtk_single_selection_set_selected(m, 0);
                }
                gint times = 1 + gtk_side_pick(4);
                for (gint t = 0; t < times; t++) {
                    guint k = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    GdkModifierType mods = 0;
                    if (gtk_side_pick(3) != 0) mods |= GDK_ALT_MASK;
                    if (gtk_side_pick(3) == 0) mods |= GDK_SHIFT_MASK;
                    if (gtk_side_pick(8) == 0) mods |= GDK_CONTROL_MASK;
                    g_string_append_printf(s, "key %s %u handled %d; ", gdk_keyval_name(k), mods, key(entry, k, mods));
                    if (dialog_of(&w) == NULL) break;
                    gtk_side_wait(w.win, 5);
                }
                break;
            }
            case 6: {
                GtkWidget* list = find_type(d, GTK_TYPE_LIST_VIEW);
                guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
                guint at = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "activate %u of %u", at, n);
                if (n > 0) g_signal_emit_by_name(list, "activate", at);
                break;
            }
            case 7: {
                GtkWidget* drop = find_type(d, GTK_TYPE_DROP_DOWN);
                guint row = gtk_side_pick(2) == 0 ? 0 : (guint)gtk_side_pick(13); /* All kinds: long lists */
                g_string_append_printf(s, "kind %u", row);
                if (drop != NULL) gtk_drop_down_set_selected(GTK_DROP_DOWN(drop), row);
                break;
            }
            case 8: {
                static const gint RESPONSES[] = {1, APP_RESPONSE_CANCEL, APP_RESPONSE_DELETE_EVENT};
                gint r = RESPONSES[gtk_side_pick(3)];
                g_string_append_printf(s, "response %d", r);
                app_dialog_response(APP_DIALOG(d), r);
                break;
            }
            default: { /* the cursor moved */
                gint line = gtk_side_pick(50);
                g_string_append_printf(s, "cursor %d", line);
                if (tab->buffer != NULL) {
                    GtkTextIter it;
                    gtk_text_buffer_get_iter_at_line(tab->buffer, &it, line);
                    gtk_text_buffer_place_cursor(tab->buffer, &it);
                }
                break;
            }
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            drop_debug_log();
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        app_dialog_dismiss_top(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 30);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_clear_object(&tab->buffer);
        g_free(tab->path);
        g_free(tab->name);
        g_free(tab);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_symbols", run);
}
