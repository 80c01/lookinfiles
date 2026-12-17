/* Differential test of quick_open (tools/rust_difftest.sh
 * src/search/quick_open.c), on the frame of gtk_side.h, linked with
 * -Wl,--wrap= of nav_history_recent, nav_history_file_opened,
 * reveal_path_in_tree, editor_open_file, explorer_set_view,
 * reload_directory and remote_path_display_name: the recent places are the
 * harness's, the explorer and editor calls recorded.
 *
 * Each side lists a project folder of its own (<run>/tree<k>/proj, written
 * "<side>" in what is compared), filled each round with random files and
 * folders (names with spaces, accents, dots, deep paths). Each round: a
 * window with the dialog overlay, the viewer box (the preview notebook) and
 * a tree view stand-in; recent folders and files drawn from the project
 * (some outside it, some missing, the folder shown). Random steps: Ctrl+P
 * (quick_open_show(), waiting for the listing) or Alt+R
 * (quick_open_show_recent()), also while a dialog is open; a query typed
 * (the search delay waited for: letters, parts of names, paths, misses,
 * empty); keys on the entry (Down, Up, Page Down / Up, Ctrl+N / P / J / K,
 * Enter, Ctrl+Enter, Escape, a letter, with or without Control); a row
 * activated; the dialog's buttons (Open, Edit, Cancel); a file of the
 * project removed (then "no longer exists"); the viewer box hidden; calls
 * with NULL. Compared after each step: the dialog's tree (title, entry,
 * rows with their markup and icons, note), the row selected, the calls to
 * the explorer and the editor, the notice, the viewer box shown, the
 * notebook's page, the focus, whether a dialog is open; every message
 * logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/quick_open.h"
#include "core/app_events.h"
#include "workspace/session_store.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

void c_quick_open_show(AppData* app);
void c_quick_open_show_recent(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* side_dir; /* <run>/tree<k> */
static RecentList recent;

/* side_dir written "<side>" */
static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    gsize n = strlen(side_dir);
    for (const gchar* p = text; *p;) {
        if (strncmp(p, side_dir, n) == 0) {
            g_string_append(s, "<side>");
            p += n;
        } else {
            g_string_append_c(s, *p++);
        }
    }
    return g_string_free(s, FALSE);
}

static void event(const gchar* what, const gchar* a, const gchar* b) {
    gchar* ma = masked(a);
    gchar* mb = masked(b);
    g_string_append_printf(events, "[%s %s %s]", what, ma, mb);
    g_free(ma);
    g_free(mb);
}

const RecentList* __wrap_nav_history_recent(AppData* app);
const RecentList* __wrap_nav_history_recent(AppData* app) {
    (void)app;
    return &recent;
}
void __wrap_nav_history_file_opened(AppData* app, const gchar* path);
void __wrap_nav_history_file_opened(AppData* app, const gchar* path) {
    (void)app;
    event("opened", path, "");
}
void __wrap_reveal_path_in_tree(AppData* app, const gchar* path);
void __wrap_reveal_path_in_tree(AppData* app, const gchar* path) {
    (void)app;
    event("reveal", path, "");
}
void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full) {
    (void)app;
    event("edit", name, full);
}
gboolean __wrap_explorer_set_view(AppData* app, gint view);
gboolean __wrap_explorer_set_view(AppData* app, gint view) {
    (void)app;
    g_string_append_printf(events, "[view %d]", view);
    return TRUE;
}
void __wrap_reload_directory(AppData* app, const gchar* dir);
void __wrap_reload_directory(AppData* app, const gchar* dir) {
    (void)app;
    event("reload", dir, "");
}
gchar* __wrap_remote_path_display_name(AppData* app, const gchar* path);
gchar* __wrap_remote_path_display_name(AppData* app, const gchar* path) {
    (void)app;
    gchar* m = masked(path);
    gchar* name = g_path_get_basename(m);
    g_free(m);
    return name;
}

/* A label's markup: its text masked, then its attributes by byte range
 * (the paths of both sides have the same length: the ranges match), as
 * the highlighted letters may split the side's folder */
static gboolean markup_masked(const GMatchInfo* info, GString* out, gpointer data) {
    (void)data;
    gchar* markup = g_match_info_fetch(info, 1);
    PangoAttrList* attrs = NULL;
    gchar* text = NULL;
    if (!pango_parse_markup(markup, -1, 0, &attrs, &text, NULL, NULL)) {
        g_string_append_printf(out, "label{bad markup %s} markup 1", markup);
        g_free(markup);
        return FALSE;
    }
    gchar* m = masked(text);
    g_string_append_printf(out, "label{%s}", m);
    g_free(m);
    GSList* list = pango_attr_list_get_attributes(attrs);
    for (GSList* l = list; l != NULL; l = l->next) {
        PangoAttribute* a = l->data;
        g_string_append_printf(out, "[%d %u..%u", a->klass->type, a->start_index, a->end_index);
        if (a->klass->type == PANGO_ATTR_FOREGROUND) {
            PangoColor c = ((PangoAttrColor*)a)->color;
            g_string_append_printf(out, " %04x%04x%04x", c.red, c.green, c.blue);
        } else if (a->klass->type == PANGO_ATTR_WEIGHT) {
            g_string_append_printf(out, " %d", ((PangoAttrInt*)a)->value);
        }
        g_string_append_c(out, ']');
    }
    g_slist_free_full(list, (GDestroyNotify)pango_attribute_destroy);
    pango_attr_list_unref(attrs);
    g_string_append(out, " markup 1");
    g_free(text);
    g_free(markup);
    return FALSE;
}

static gchar* dump_masked(GtkWidget* w) {
    static GRegex* re;
    if (re == NULL) re = g_regex_new("label\\[(.*?)\\] markup 1", 0, 0, NULL);
    gchar* dump = widget_dump(w);
    gchar* parsed = g_regex_replace_eval(re, dump, -1, 0, 0, markup_masked, NULL, NULL);
    gchar* m = masked(parsed);
    g_free(parsed);
    g_free(dump);
    return m;
}

typedef struct {
    GtkWidget* win;
    AppData* app;
    GtkWidget* elsewhere;
} World;

/* GLib's and GTK's debug messages (a symbolic icon drawn with a mask, the
 * listing task of a dialog closed before it ended finalized without
 * returning, as in the C) come at their own times: left out */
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
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

static const gchar* focus_name(World* w) {
    GtkWidget* f = gtk_root_get_focus(GTK_ROOT(w->win));
    GtkWidget* d = dialog_of(w);
    if (f == NULL) return "none";
    if (d != NULL && (f == d || gtk_widget_is_ancestor(f, d))) return G_OBJECT_TYPE_NAME(f);
    if (f == w->app->tree_view) return "tree";
    if (f == w->elsewhere) return "elsewhere";
    if (gtk_widget_is_ancestor(f, w->app->notebook)) return "in notebook";
    return G_OBJECT_TYPE_NAME(f);
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkWidget* d = dialog_of(w);
    g_string_append_printf(s, "open %d viewer %d page %d focus %s events %s\n", app_dialog_is_open(GTK_WINDOW(w->win)),
                           gtk_widget_get_visible(w->app->viewer_box),
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(w->app->notebook)), focus_name(w), events->str);
    const gchar* notice = app_notice_get(w->app, NULL, NULL);
    gchar* mn = masked(notice);
    g_string_append_printf(s, "notice %s\n", mn);
    g_free(mn);
    if (d != NULL) {
        gchar* md = dump_masked(d);
        g_string_append(s, md);
        g_free(md);
        GtkWidget* list = find_type(d, GTK_TYPE_LIST_VIEW);
        GtkSelectionModel* m = list != NULL ? gtk_list_view_get_model(GTK_LIST_VIEW(list)) : NULL;
        if (m != NULL) {
            guint n = g_list_model_get_n_items(G_LIST_MODEL(m));
            g_string_append_printf(s, "rows %u selected %u:", n, gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)));
            for (guint i = 0; i < n && i < 40; i++) {
                GtkStringObject* o = g_list_model_get_item(G_LIST_MODEL(m), i);
                gchar* mo = masked(gtk_string_object_get_string(o));
                g_string_append_printf(s, " %s", mo);
                g_free(mo);
                g_object_unref(o);
            }
            g_string_append_c(s, '\n');
        }
    }
    return g_string_free(s, FALSE);
}

static const gchar* const NAMES[] = {"main.c", "README.md", "a b.txt", "été.org", ".hidden", "Makefile", "x.tar.gz",
                                     "notes", "image.png", "util.h", "test_main.c", "data.json"};
static const gchar* const DIRS[] = {"src", "src/core", "docs", "tests", "deep/er/still", "ç dir"};
static const gchar* const QUERIES[] = {"", "m", "main", "mc", "src/c", "rdme", "zzz", "ét", "a b", ".h", "s/c/m",
                                       "TEST", "json", "/", "u"};

static gchar* proj_path(const gchar* rel) {
    return g_build_filename(side_dir, "proj", rel, NULL);
}

static void fill_project(GPtrArray* made) {
    gchar* proj = proj_path(NULL);
    gtk_side_remove_tree(proj);
    g_mkdir_with_parents(proj, 0700);
    g_ptr_array_add(made, proj);
    gint n = 1 + gtk_side_pick(30);
    for (gint i = 0; i < n; i++) {
        gchar* rel = gtk_side_pick(3) == 0 ? g_strdup(GTK_SIDE_SOME(NAMES))
                                           : g_build_filename(GTK_SIDE_SOME(DIRS), GTK_SIDE_SOME(NAMES), NULL);
        gchar* path = proj_path(rel);
        gchar* dir = g_path_get_dirname(path);
        g_mkdir_with_parents(dir, 0700);
        g_file_set_contents(path, "x", -1, NULL);
        g_ptr_array_add(made, path);
        g_free(dir);
        g_free(rel);
    }
}

static void random_recent(GPtrArray* made, const gchar* base) {
    g_ptr_array_set_size(recent.folders, 0);
    g_ptr_array_set_size(recent.files, 0);
    gint nf = gtk_side_pick(5);
    for (gint i = 0; i < nf; i++) {
        gint k = gtk_side_pick(4);
        if (k == 0) g_ptr_array_add(recent.folders, g_strdup(base));
        else if (k == 1) g_ptr_array_add(recent.folders, g_strdup("/nonexistent/folder"));
        else g_ptr_array_add(recent.folders, proj_path(GTK_SIDE_SOME(DIRS)));
    }
    gint n = gtk_side_pick(4) == 0 ? gtk_side_pick(2) : 2 + gtk_side_pick(5);
    for (gint i = 0; i < n; i++) {
        gint k = gtk_side_pick(6);
        if (k == 0) g_ptr_array_add(recent.files, g_strdup("/elsewhere/file.txt"));
        else if (k == 1) /* beside the project, its name a prefix */
            g_ptr_array_add(recent.files, g_build_filename(side_dir, "proj_", GTK_SIDE_SOME(NAMES), NULL));
        else g_ptr_array_add(recent.files, g_strdup(g_ptr_array_index(made, gtk_side_pick((gint)made->len))));
    }
}

/* Until the project is listed (its worker, slower under load than the
 * settling's frames), at most 20 s */
static void wait_listed(World* w) {
    for (gint i = 0; i < 1000; i++) {
        GtkWidget* d = dialog_of(w);
        gchar* dump = d != NULL ? widget_dump(d) : NULL;
        gboolean listing = dump != NULL && strstr(dump, "Listing the project files") != NULL;
        g_free(dump);
        if (!listing) break;
        gtk_side_wait(w->win, 20);
    }
    gtk_side_settle_for(w->win, 3000);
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

static const guint KEYS[] = {GDK_KEY_Down,     GDK_KEY_Up,        GDK_KEY_Page_Down, GDK_KEY_Page_Up, GDK_KEY_KP_Down,
                             GDK_KEY_Return,   GDK_KEY_KP_Enter,  GDK_KEY_Escape,    GDK_KEY_n,       GDK_KEY_p,
                             GDK_KEY_j,        GDK_KEY_k,         GDK_KEY_N,         GDK_KEY_a,       GDK_KEY_Down,
                             GDK_KEY_KP_Up,    GDK_KEY_ISO_Enter, GDK_KEY_KP_Page_Up, GDK_KEY_Down,    GDK_KEY_Down,
                             GDK_KEY_Page_Down, GDK_KEY_Page_Down, GDK_KEY_KP_Page_Down, GDK_KEY_Up};

static void run(guint rounds) {
    events = g_string_new(NULL);
    side_dir = g_strdup_printf("%s/tree%d", gtk_side_dir, gtk_side_me); /* not side<k>: the records */
    recent.folders = g_ptr_array_new_with_free_func(g_free);
    recent.files = g_ptr_array_new_with_free_func(g_free);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        GPtrArray* made = g_ptr_array_new_with_free_func(g_free);
        fill_project(made);
        app->base_dir = gtk_side_pick(6) == 0 ? proj_path("src") : proj_path(NULL);
        g_mkdir_with_parents(app->base_dir, 0700);
        random_recent(made, app->base_dir);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 700);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        app->tree_view = gtk_button_new_with_label("tree");
        w.elsewhere = gtk_button_new_with_label("elsewhere");
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_button_new_with_label("preview"), gtk_label_new("Preview"));
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_button_new_with_label("other"), gtk_label_new("Other"));
        gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_box_append(GTK_BOX(box), app->tree_view);
        gtk_box_append(GTK_BOX(box), w.elsewhere);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(box));
        app->window = GTK_WINDOW(w.win);
        if (gtk_side_pick(3) == 0) gtk_widget_set_visible(app->viewer_box, FALSE);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_widget_grab_focus(w.elsewhere);
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 4 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            GtkWidget* d = dialog_of(&w);
            GtkWidget* entry = find_type(d, GTK_TYPE_SEARCH_ENTRY);
            gint what = d == NULL ? (gtk_side_pick(5) == 0 ? 9 + gtk_side_pick(3) : gtk_side_pick(2))
                                  : gtk_side_pick(16);
            if (what >= 12) what = 4; /* keys more often */
            switch (what) {
            case 0:
                g_string_append(s, "show");
                CALL(quick_open_show)(app);
                CALL(quick_open_show)(NULL);
                wait_listed(&w);
                break;
            case 1:
                g_string_append(s, "recent");
                CALL(quick_open_show_recent)(app);
                CALL(quick_open_show_recent)(NULL);
                break;
            case 2:
            case 3: {
                const gchar* q = GTK_SIDE_SOME(QUERIES);
                g_string_append_printf(s, "query '%s'", q);
                gtk_editable_set_text(GTK_EDITABLE(entry), q);
                gtk_side_wait(w.win, 120); /* the search delay */
                break;
            }
            case 4:
            case 5:
            case 6: {
                gint times = 1 + gtk_side_pick(4);
                for (gint t = 0; t < times; t++) {
                    guint k = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    GdkModifierType mods = gtk_side_pick(3) == 0 ? GDK_CONTROL_MASK : 0;
                    g_string_append_printf(s, "key %s %u handled %d; ", gdk_keyval_name(k), mods, key(entry, k, mods));
                    if (dialog_of(&w) == NULL) break;
                    gtk_side_wait(w.win, 5);
                }
                break;
            }
            case 7: {
                GtkWidget* list = find_type(d, GTK_TYPE_LIST_VIEW);
                guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
                guint at = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "activate %u of %u", at, n);
                if (n > 0) g_signal_emit_by_name(list, "activate", at);
                break;
            }
            case 8: {
                static const gint RESPONSES[] = {1, 2, APP_RESPONSE_CANCEL, APP_RESPONSE_DELETE_EVENT};
                gint r = RESPONSES[gtk_side_pick(4)];
                g_string_append_printf(s, "response %d", r);
                app_dialog_response(APP_DIALOG(d), r);
                break;
            }
            case 9: { /* a file removed */
                guint k = made->len > 1 ? 1 + (guint)gtk_side_pick((gint)made->len - 1) : 0;
                gchar* m = masked(g_ptr_array_index(made, k));
                g_string_append_printf(s, "remove %s", m);
                g_free(m);
                g_unlink(g_ptr_array_index(made, k));
                break;
            }
            case 10: {
                gboolean v = gtk_side_pick(2);
                g_string_append_printf(s, "viewer %d", v);
                gtk_widget_set_visible(app->viewer_box, v);
                gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
                break;
            }
            default:
                g_string_append(s, "wait");
                gtk_side_wait(w.win, 50);
                break;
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
        gtk_side_wait(NULL, 50);
        app_events_free(app);
        g_free(app->base_dir);
        g_free(app);
        g_ptr_array_unref(made);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "quick_open", run);
}
