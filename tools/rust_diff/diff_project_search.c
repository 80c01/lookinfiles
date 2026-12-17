/* Differential test of project_search (tools/rust_difftest.sh
 * src/search/project_search.c), on the frame of gtk_side.h, linked with
 * -Wl,--wrap= of code_refs_show_searching, code_refs_show_search,
 * code_refs_set_search, code_refs_detach_search, code_refs_attach_search
 * and editor_current_tab: the Search tab is the harness's (the results it
 * is given recorded, pages it makes for the workspaces), the current
 * editor tab too (a buffer with a selection or none).
 *
 * Each side searches a project folder of its own (<run>/tree<k>/proj,
 * written "<side>"), filled each round with random files (lines with
 * words, cases, accents, regex characters; build/ and .hidden folders,
 * notes.xml files, half the rounds one with text and markup, a .gitignore). Each round: a window with the dialog
 * overlay, 1 to 3 workspaces. Random steps: Ctrl+Shift+F
 * (project_search_show()) or its notes form (project_search_show_notes()
 * with an area: excluded globs, the XML files of which only the text is
 * searched), with or without an editor selection (one line, several
 * lines, empty); in the dialog: a text typed (words, invalid and valid
 * regular expressions, empty), an option toggled by its button (regex and
 * letters in order often, often both turned on one after the other) or by its
 * Alt key (one to three keys, with other modifiers too), the include / exclude globs, the
 * ignored files check, Search (also right after a word of the files typed),
 * Cancel; the current workspace
 * switched (project_search_workspace_hidden() then _shown()); a workspace
 * removed (project_search_workspace_removed(), also while its search
 * runs); calls with NULL. After a search, waited for until its results
 * come. Compared after each step: the dialog's tree (entry, options and
 * their sensitivity, error, filters, note), the Search tab's calls (the
 * query, the results sorted: path, line, column, length, text; the root,
 * the description, the note of what stopped it, the area, the page given
 * for a hidden workspace), every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/project_search.h"
#include "code/code_index.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_project_search_show(AppData* app);
void c_project_search_show_notes(AppData* app, const gchar* notes_root, const SearchArea* area);
void c_project_search_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_project_search_workspace_shown(AppData* app, VirtualLayout* ws);
void c_project_search_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* side_dir; /* <run>/tree<k> */
static EditorTab* tab;  /* the current editor tab, or NULL */
static GtkWidget* shown_page; /* the Search page in the notebook (a label), or NULL */
static gboolean waiting;      /* a search shown as running, its results not given yet */
static gint pages_made;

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

static void add_masked(const gchar* label, const gchar* text) {
    gchar* m = masked(text);
    g_string_append_printf(events, " %s '%s'", label, m);
    g_free(m);
}

static gint compare_refs(gconstpointer a, gconstpointer b) {
    const CodeReference* x = *(CodeReference* const*)a;
    const CodeReference* y = *(CodeReference* const*)b;
    gint c = g_strcmp0(x->path, y->path);
    if (c != 0) return c;
    if (x->line != y->line) return x->line < y->line ? -1 : 1;
    return x->column < y->column ? -1 : x->column > y->column;
}

static void add_refs(GPtrArray* refs) {
    if (refs == NULL) {
        g_string_append(events, " refs NULL");
        return;
    }
    GPtrArray* sorted = g_ptr_array_copy(refs, NULL, NULL);
    g_ptr_array_set_free_func(sorted, NULL); /* the copy took the free function: the refs stay the module's */
    g_ptr_array_sort(sorted, compare_refs);
    g_string_append_printf(events, " %u refs:", sorted->len);
    for (guint i = 0; i < sorted->len; i++) {
        const CodeReference* r = g_ptr_array_index(sorted, i);
        gchar* p = masked(r->path);
        g_string_append_printf(events, "\n  %s:%d:%d:%d %s", p, r->line, r->column, r->length, r->text);
        g_free(p);
    }
    g_ptr_array_unref(sorted);
}

void __wrap_code_refs_show_searching(AppData* app, const gchar* query, const gchar* root);
void __wrap_code_refs_show_searching(AppData* app, const gchar* query, const gchar* root) {
    (void)app;
    g_string_append_printf(events, "[searching '%s'", query);
    add_masked("root", root);
    g_string_append(events, "]");
    waiting = TRUE;
}

static void results(const gchar* what, const gchar* query, GPtrArray* refs, const gchar* root, const gchar* how,
                    const gchar* note, const SearchArea* area) {
    g_string_append_printf(events, "[%s '%s'", what, query);
    add_masked("root", root);
    add_masked("how", how);
    add_masked("note", note);
    g_string_append_printf(events, " area %d", area != NULL);
    add_refs(refs);
    g_string_append(events, "]");
    waiting = FALSE;
}

void __wrap_code_refs_show_search(AppData* app, const gchar* query, GPtrArray* refs, const gchar* root,
                                  const gchar* how, const gchar* note, const SearchArea* area);
void __wrap_code_refs_show_search(AppData* app, const gchar* query, GPtrArray* refs, const gchar* root,
                                  const gchar* how, const gchar* note, const SearchArea* area) {
    (void)app;
    results("show", query, refs, root, how, note, area);
}

void __wrap_code_refs_set_search(GtkWidget* page, const gchar* query, GPtrArray* refs, const gchar* root,
                                 const gchar* how, const gchar* note, const SearchArea* area);
void __wrap_code_refs_set_search(GtkWidget* page, const gchar* query, GPtrArray* refs, const gchar* root,
                                 const gchar* how, const gchar* note, const SearchArea* area) {
    gchar* what = g_strdup_printf("set on %s", page != NULL ? gtk_label_get_text(GTK_LABEL(page)) : "NULL");
    results(what, query, refs, root, how, note, area);
    g_free(what);
}

/* The page shown is taken out (a new one each time a search is shown) */
GtkWidget* __wrap_code_refs_detach_search(AppData* app);
GtkWidget* __wrap_code_refs_detach_search(AppData* app) {
    (void)app;
    GtkWidget* page = shown_page;
    shown_page = NULL;
    g_string_append_printf(events, "[detach %s]", page != NULL ? gtk_label_get_text(GTK_LABEL(page)) : "none");
    return page; /* the ref the harness held */
}

void __wrap_code_refs_attach_search(AppData* app, GtkWidget* page);
void __wrap_code_refs_attach_search(AppData* app, GtkWidget* page) {
    (void)app;
    g_string_append_printf(events, "[attach %s]", gtk_label_get_text(GTK_LABEL(page)));
    if (shown_page != NULL) g_object_unref(shown_page);
    shown_page = page;
}

EditorTab* __wrap_editor_current_tab(AppData* app);
EditorTab* __wrap_editor_current_tab(AppData* app) {
    (void)app;
    return tab;
}

static const SearchArea NOTES_AREA = {"*.tmp, trash/", "notes.xml", NULL, NULL};
static const SearchArea NOTES_AREA_PLAIN = {NULL, NULL, NULL, NULL};

static const gchar* const WORDS[] = {"alpha", "Alpha", "ALPHA", "beta", "été", "a.b", "x(y)", "foo_bar", "editor_vim",
                                     "  indented alpha", "\tTab beta", "<p>alpha</p>", "<note text=\"beta\"/>"};
static const gchar* const FILES[] = {"a.c", "b.txt", "src/c.h", "src/deep/d.md", "build/out.o", ".hidden/h.c",
                                     "notes.xml", "sub/notes.xml", "x.tmp", "trash/t.txt", "e é.txt", "z.min.js"};

static gchar* proj_path(const gchar* rel) {
    return g_build_filename(side_dir, "proj", rel, NULL);
}

static void fill_project(void) {
    gchar* proj = proj_path(NULL);
    gtk_side_remove_tree(proj);
    g_mkdir_with_parents(proj, 0700);
    g_free(proj);
    gint n = 1 + gtk_side_pick(12);
    for (gint i = 0; i < n; i++) {
        gchar* path = proj_path(GTK_SIDE_SOME(FILES));
        gchar* dir = g_path_get_dirname(path);
        g_mkdir_with_parents(dir, 0700);
        GString* text = g_string_new(NULL);
        gint lines = gtk_side_pick(6);
        for (gint l = 0; l < lines; l++) {
            gint words = 1 + gtk_side_pick(3);
            for (gint k = 0; k < words; k++) g_string_append_printf(text, "%s%s", k ? " " : "", GTK_SIDE_SOME(WORDS));
            g_string_append_c(text, '\n');
        }
        g_file_set_contents(path, text->str, -1, NULL);
        g_string_free(text, TRUE);
        g_free(dir);
        g_free(path);
    }
    if (gtk_side_pick(2) == 0) { /* notes: text and markup */
        gchar* xml = proj_path(gtk_side_pick(2) == 0 ? "notes.xml" : "sub/notes.xml");
        gchar* dir = g_path_get_dirname(xml);
        g_mkdir_with_parents(dir, 0700);
        g_file_set_contents(xml, "<p>alpha</p>\n<note text=\"beta\"/>\n<p>beta <b>alpha</b></p>\n", -1, NULL);
        g_free(dir);
        g_free(xml);
    }
    if (gtk_side_pick(3) == 0) {
        gchar* ignore = proj_path(".gitignore");
        g_file_set_contents(ignore, "build/\n*.min.js\n", -1, NULL);
        g_free(ignore);
    }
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

static void collect(GtkWidget* w, GType type, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, type, out);
    }
}

typedef struct {
    GtkWidget* win;
    AppData* app;
} World;

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkWidget* d = dialog_of(w);
    g_string_append_printf(s, "open %d ws %d/%d shown page %s waiting %d\n", app_dialog_is_open(GTK_WINDOW(w->win)),
                           w->app->current_ws, w->app->num_workspaces,
                           shown_page != NULL ? gtk_label_get_text(GTK_LABEL(shown_page)) : "none", waiting);
    if (d != NULL) {
        gchar* dump = widget_dump(d);
        gchar* md = masked(dump);
        g_string_append(s, md);
        g_free(md);
        g_free(dump);
        GtkWidget* entry = find_type(d, GTK_TYPE_ENTRY);
        if (entry != NULL) {
            gint a = 0, b = 0;
            gtk_editable_get_selection_bounds(GTK_EDITABLE(entry), &a, &b);
            g_string_append_printf(s, "entry selection %d..%d focus %d\n", a, b,
                                   gtk_widget_is_ancestor(gtk_root_get_focus(GTK_ROOT(w->win)), entry));
        }
    }
    return g_string_free(s, FALSE);
}

static const gchar* const QUERIES[] = {"alpha", "Alpha", "beta", "a.b", "x(y)", "(", "[a-", "al.ha", "edvim", "été",
                                       "", "   ", "foo", "p>al", "zzz", "\\bbeta\\b", "alpha|beta"};
static const gchar* const GLOBS[] = {"", "*.c", "src/", "build/", "*.txt, *.md", "/a.c", "notes.xml", "[", "*.xml"};
static const guint ALT_KEYS[] = {GDK_KEY_m, GDK_KEY_w, GDK_KEY_r, GDK_KEY_l, GDK_KEY_M, GDK_KEY_x, GDK_KEY_L};
static const GdkModifierType MODS[] = {GDK_ALT_MASK, GDK_ALT_MASK, GDK_ALT_MASK | GDK_SHIFT_MASK,
                                       GDK_ALT_MASK | GDK_CONTROL_MASK, 0, GDK_CONTROL_MASK};

static gboolean dialog_key(GtkWidget* d, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(d);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            gboolean h = FALSE;
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &h);
            handled |= h;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static GtkWidget* find_button(GtkWidget* root, const gchar* label) {
    if (GTK_IS_BUTTON(root) && g_strcmp0(gtk_button_get_label(GTK_BUTTON(root)), label) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_button(c, label);
        if (found != NULL) return found;
    }
    return NULL;
}

/* Until the search shown as running gives its results (at most 5 s) */
static void wait_results(World* w) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (waiting && g_get_monotonic_time() < end) gtk_side_wait(w->win, 10);
}

static void random_tab(void) {
    if (tab != NULL) {
        g_object_unref(tab->buffer);
        g_free(tab);
        tab = NULL;
    }
    gint k = gtk_side_pick(4);
    if (k == 0) return;
    tab = g_new0(EditorTab, 1);
    tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(tab->buffer, "int alpha = beta;\nsecond été line\n", -1);
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &a, gtk_side_pick(6));
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &b, k == 1 ? 9 : k == 2 ? 25 : gtk_side_pick(6));
    gtk_text_buffer_select_range(tab->buffer, &a, &b);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    side_dir = g_strdup_printf("%s/tree%d", gtk_side_dir, gtk_side_me); /* not side<k>: the records */
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        fill_project();
        app->base_dir = gtk_side_pick(5) == 0 ? proj_path("src") : proj_path(NULL);
        g_mkdir_with_parents(app->base_dir, 0700);
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 700);
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(gtk_label_new("explorer")));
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
            gint what = d == NULL ? gtk_side_pick(7) : 5 + gtk_side_pick(10);
            if (d == NULL && what >= 5) what = what == 5 ? 2 : 3; /* the notes form and switches more often */
            switch (what) {
            case 0:
            case 1:
                random_tab();
                g_string_append_printf(s, "show (tab %d)", tab != NULL);
                CALL(project_search_show)(app);
                CALL(project_search_show)(NULL);
                break;
            case 2: {
                random_tab();
                const SearchArea* area = gtk_side_pick(3) == 0 ? &NOTES_AREA_PLAIN : &NOTES_AREA;
                gchar* notes = proj_path(gtk_side_pick(3) == 0 ? "sub" : NULL);
                g_string_append_printf(s, "notes (tab %d, area %d)", tab != NULL, area == &NOTES_AREA);
                CALL(project_search_show_notes)(app, notes, area);
                CALL(project_search_show_notes)(app, NULL, area);
                CALL(project_search_show_notes)(app, notes, NULL);
                g_free(notes);
                break;
            }
            case 3: { /* switch workspace */
                gint to = gtk_side_pick(app->num_workspaces);
                g_string_append_printf(s, "switch %d -> %d", app->current_ws, to);
                CALL(project_search_workspace_hidden)(app, &app->workspaces[app->current_ws]);
                app->current_ws = to;
                CALL(project_search_workspace_shown)(app, &app->workspaces[to]);
                if (gtk_side_pick(2) == 0 && shown_page == NULL) {
                    /* a Search page shown in this workspace (made by a search) */
                    shown_page = g_object_ref_sink(gtk_label_new(NULL));
                    gchar* name = g_strdup_printf("page%d", ++pages_made);
                    gtk_label_set_text(GTK_LABEL(shown_page), name);
                    g_free(name);
                    g_string_append_printf(s, " (a page shown: %s)", gtk_label_get_text(GTK_LABEL(shown_page)));
                }
                break;
            }
            case 4: { /* a workspace removed (the last one, as workspace.c compacts) */
                gint k = gtk_side_pick(app->num_workspaces);
                g_string_append_printf(s, "remove %d (current %d)", k, app->current_ws);
                CALL(project_search_workspace_removed)(app, &app->workspaces[k]);
                if (k == app->current_ws) waiting = FALSE; /* its search stopped */
                break;
            }
            case 5:
            case 6: {
                const gchar* q = GTK_SIDE_SOME(QUERIES);
                g_string_append_printf(s, "type '%s'", q);
                gtk_editable_set_text(GTK_EDITABLE(find_type(d, GTK_TYPE_ENTRY)), q);
                break;
            }
            case 7: {
                GPtrArray* toggles = g_ptr_array_new();
                collect(d, GTK_TYPE_TOGGLE_BUTTON, toggles);
                guint k = gtk_side_pick(2) == 0 ? 2 + (guint)gtk_side_pick(2) : (guint)gtk_side_pick((gint)toggles->len);
                GtkWidget* t = g_ptr_array_index(toggles, k);
                g_string_append_printf(s, "click option %u sensitive %d", k, gtk_widget_get_sensitive(t));
                if (gtk_widget_get_sensitive(t)) {
                    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(t), !gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(t)));
                }
                if (gtk_side_pick(2) == 0) { /* regex and letters in order turned on, one then the other */
                    guint first = 2 + (guint)gtk_side_pick(2);
                    g_string_append_printf(s, ", then option %u on, then option %u on", first, 5 - first);
                    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(g_ptr_array_index(toggles, first)), TRUE);
                    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(g_ptr_array_index(toggles, 5 - first)), TRUE);
                }
                g_ptr_array_unref(toggles);
                break;
            }
            case 8: {
                gint times = 1 + gtk_side_pick(3);
                for (gint t = 0; t < times; t++) {
                    guint k = ALT_KEYS[gtk_side_pick(G_N_ELEMENTS(ALT_KEYS))];
                    GdkModifierType m = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                    g_string_append_printf(s, "key %s %u handled %d; ", gdk_keyval_name(k), m, dialog_key(d, k, m));
                }
                break;
            }
            case 9: {
                GPtrArray* entries = g_ptr_array_new();
                collect(d, GTK_TYPE_ENTRY, entries);
                if (entries->len >= 3) {
                    guint k = 1 + (guint)gtk_side_pick(2);
                    const gchar* g = GTK_SIDE_SOME(GLOBS);
                    g_string_append_printf(s, "filter %u '%s'", k, g);
                    gtk_editable_set_text(GTK_EDITABLE(g_ptr_array_index(entries, k)), g);
                } else {
                    g_string_append(s, "no filters");
                }
                GtkWidget* check = find_type(d, GTK_TYPE_CHECK_BUTTON);
                if (check != NULL && gtk_side_pick(3) == 0) {
                    gtk_check_button_set_active(GTK_CHECK_BUTTON(check), !gtk_check_button_get_active(GTK_CHECK_BUTTON(check)));
                    g_string_append(s, " ignored toggled");
                }
                g_ptr_array_unref(entries);
                break;
            }
            case 14: { /* a word of the files typed, then Search */
                static const gchar* const FOUND[] = {"alpha", "beta", "été", "a.b", "Alpha", "p>al", "note"};
                const gchar* q = GTK_SIDE_SOME(FOUND);
                g_string_append_printf(s, "type '%s' and search", q);
                gtk_editable_set_text(GTK_EDITABLE(find_type(d, GTK_TYPE_ENTRY)), q);
                app_dialog_response(APP_DIALOG(d), 1);
                gtk_side_settle(w.win);
                wait_results(&w);
                break;
            }
            case 10:
            case 11: {
                GtkWidget* search = find_button(d, "_Search");
                g_string_append_printf(s, "Search clicked (sensitive %d)", gtk_widget_get_sensitive(search));
                app_dialog_response(APP_DIALOG(d), 1); /* as the button would, even insensitive */
                gtk_side_settle(w.win);
                wait_results(&w);
                break;
            }
            case 12:
                g_string_append(s, "Cancel");
                app_dialog_response(APP_DIALOG(d), gtk_side_pick(2) ? APP_RESPONSE_CANCEL : APP_RESPONSE_DELETE_EVENT);
                break;
            default:
                g_string_append(s, "wait");
                gtk_side_wait(w.win, 30);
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
        app_dialog_dismiss_top(GTK_WINDOW(w.win));
        for (gint k = 0; k < app->num_workspaces; k++) CALL(project_search_workspace_removed)(app, &app->workspaces[k]);
        waiting = FALSE;
        if (shown_page != NULL) g_clear_object(&shown_page);
        gtk_side_wait(w.win, 30);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 100); /* searches cancelled end */
        g_string_truncate(events, 0);
        app_events_free(app);
        g_free(app->base_dir);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "project_search", run);
}
