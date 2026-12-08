/* Differential test of deep_search_bookmark (tools/rust_difftest.sh
 * src/search/deep_search_bookmark.c), on the frame of gtk_side.h, linked
 * with -Wl,--wrap= of bookmarks_loaded, bookmarks_folder_names,
 * bookmarks_add_fixed_at, bookmark_message, deep_search_tab_read_saved and
 * deep_search_tab_run_saved: the bookmarks and the Deep Search tab are the
 * harness's (criteria it draws, folders it names, calls it records).
 *
 * Each round: a window with the dialog overlay, an AppData. Random steps:
 * deep_search_bookmark_save() (bookmarks loaded or not, a tab or none,
 * criteria at random: a folder or the current one, names, sizes...; the
 * saves made to fail at times: the searches folder a file), its dialog
 * answered from the main loop it runs: a name typed (empty, blanks, words)
 * or kept, a folder chosen, the check toggled, Save, Cancel or Enter;
 * deep_search_bookmark_open() of a search saved before, of an invalid
 * target, of a missing file, of NULL, with a NULL app. Compared after each
 * step: the dialog's tree and its hint after each toggle, the bookmark
 * added (name, folder, target with its id masked, the file saved read
 * back), the message shown, the notice, the criteria given to the tab,
 * app->deep_search_open_target taken; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/deep_search_bookmark.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "search/deep_search_store.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

void c_deep_search_bookmark_save(AppData* app);
void c_deep_search_bookmark_open(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean loaded, has_tab;
static gint n_folders;
static guint def_folder;
static SavedDeepSearch criteria; /* what the tab gives */
static GtkWidget* win;
static gint answer; /* 0 Save, 1 Cancel, 2 Enter in the name, 3 Escape */

/* A saved search id (hex) as "<id>", the random suffix of the temporary
 * file g_file_set_contents() writes as ".<tmp>" */
static gchar* masked(const gchar* text) {
    static GRegex *id, *tmp;
    if (id == NULL) id = g_regex_new("[0-9a-f]{16}", 0, 0, NULL);
    static GRegex* side;
    if (tmp == NULL) tmp = g_regex_new("\\.ini\\.[A-Za-z0-9]{6}", 0, 0, NULL);
    if (side == NULL) side = g_regex_new("/XDG_CONFIG_HOME/side[01]/", 0, 0, NULL);
    if (text == NULL) return g_strdup("(null)");
    gchar* a = g_regex_replace_literal(id, text, -1, 0, "<id>", 0, NULL);
    gchar* b = g_regex_replace_literal(tmp, a, -1, 0, ".ini.<tmp>", 0, NULL);
    gchar* c = g_regex_replace_literal(side, b, -1, 0, "/XDG_CONFIG_HOME/<side>/", 0, NULL);
    g_free(a);
    g_free(b);
    return c;
}

static void saved_text(GString* s, const SavedDeepSearch* v) {
#define STR(f) g_string_append_printf(s, " " #f "=%s", v->f != NULL ? v->f : "(null)")
    STR(folder);
    g_string_append_printf(s, " current %d", v->use_current_folder);
    STR(name);
    STR(extensions);
    g_string_append_printf(s, " family %d", v->family);
    STR(content);
    g_string_append_printf(s, " opts %d%d%d%d kind %d", v->content_opts.match_case, v->content_opts.whole_word,
                           v->content_opts.regex, v->content_opts.fuzzy, v->kind);
    STR(min_size);
    STR(max_size);
    STR(after);
    STR(before);
    STR(exclude);
    STR(depth);
    g_string_append_printf(s, " hidden %d onefs %d", v->hidden, v->one_filesystem);
#undef STR
}

gboolean __wrap_bookmarks_loaded(const AppData* app);
gboolean __wrap_bookmarks_loaded(const AppData* app) {
    (void)app;
    return loaded;
}

gchar** __wrap_bookmarks_folder_names(AppData* app, guint* out_default);
gchar** __wrap_bookmarks_folder_names(AppData* app, guint* out_default) {
    (void)app;
    gchar** v = g_new0(gchar*, n_folders + 1);
    for (gint i = 0; i < n_folders; i++) v[i] = i == 0 ? g_strdup("Bookmarks") : g_strdup_printf("  Folder %d", i);
    *out_default = def_folder;
    return v;
}

void __wrap_bookmarks_add_fixed_at(AppData* app, const gchar* name, const gchar* target, guint folder_idx);
void __wrap_bookmarks_add_fixed_at(AppData* app, const gchar* name, const gchar* target, guint folder_idx) {
    (void)app;
    gchar* t = masked(target);
    g_string_append_printf(events, "[add '%s' %s folder %u", name, t, folder_idx);
    g_free(t);
    gchar* path = deep_search_store_path(deep_search_target_id(target));
    SavedDeepSearch* back = deep_search_store_load(path);
    if (back != NULL) {
        g_string_append(events, " file");
        saved_text(events, back);
        saved_deep_search_free(back);
    } else {
        g_string_append(events, " no file");
    }
    g_free(path);
    g_string_append(events, "]");
}

gboolean __wrap_bookmark_message(AppData* app, const gchar* title, const gchar* message, const gchar* ok_label,
                                 const gchar* cancel_label);
gboolean __wrap_bookmark_message(AppData* app, const gchar* title, const gchar* message, const gchar* ok_label,
                                 const gchar* cancel_label) {
    (void)app;
    gchar* m = masked(message);
    g_string_append_printf(events, "[message '%s' '%s' '%s' '%s']", title, m, ok_label,
                           cancel_label ? cancel_label : "(null)");
    g_free(m);
    return TRUE;
}

gboolean __wrap_deep_search_tab_read_saved(AppData* app, SavedDeepSearch* out);
gboolean __wrap_deep_search_tab_read_saved(AppData* app, SavedDeepSearch* out) {
    (void)app;
    g_string_append_printf(events, "[read %d]", has_tab);
    if (!has_tab) return FALSE;
    *out = criteria;
#define DUP(f) out->f = g_strdup(criteria.f)
    DUP(folder);
    DUP(name);
    DUP(extensions);
    DUP(content);
    DUP(min_size);
    DUP(max_size);
    DUP(after);
    DUP(before);
    DUP(exclude);
    DUP(depth);
#undef DUP
    return TRUE;
}

void __wrap_deep_search_tab_run_saved(AppData* app, const SavedDeepSearch* saved);
void __wrap_deep_search_tab_run_saved(AppData* app, const SavedDeepSearch* saved) {
    g_string_append_printf(events, "[run app %d", app != NULL);
    saved_text(events, saved);
    g_string_append(events, "]");
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* find_button(GtkWidget* root, const gchar* label) {
    if (GTK_IS_BUTTON(root) && g_strcmp0(gtk_button_get_label(GTK_BUTTON(root)), label) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_button(c, label);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The hint: the last label of the dialog's content */
static const gchar* hint_text(GtkWidget* dialog) {
    GtkWidget* check = find_type(dialog, GTK_TYPE_CHECK_BUTTON);
    GtkWidget* hint = check != NULL ? gtk_widget_get_next_sibling(check) : NULL;
    return hint != NULL && GTK_IS_LABEL(hint) ? gtk_label_get_text(GTK_LABEL(hint)) : "(no hint)";
}

static const gchar* const NAMES[] = {"", "   ", "Photos", "  big files  ", "ç&<b>", "a/b"};

/* The dialog answered from the loop app_dialog_run() runs */
static gboolean activated; /* Enter sent: the next tick checks it closed the dialog */

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_type(gtk_window_get_child(GTK_WINDOW(win)), APP_TYPE_DIALOG);
    if (activated) {
        activated = FALSE;
        if (dialog == NULL) return G_SOURCE_REMOVE;
        g_string_append(events, "[still open: Cancel]");
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
        return G_SOURCE_REMOVE;
    }
    if (dialog == NULL) {
        g_string_append(events, "[no dialog yet]");
        return G_SOURCE_CONTINUE;
    }
    gchar* dump = widget_dump(dialog);
    /* The drop-down's popover (hidden) gets its width at a layout of its own time */
    static GRegex* popover;
    if (popover == NULL) popover = g_regex_new("(GtkPopover [^\n]*?) request -?\\d+x-?\\d+", 0, 0, NULL);
    gchar* steady = g_regex_replace(popover, dump, -1, 0, "\\1", 0, NULL);
    g_string_append_printf(events, "[dialog\n%s hint '%s']", steady, hint_text(dialog));
    g_free(steady);
    g_free(dump);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (gtk_side_pick(3) != 0) gtk_editable_set_text(GTK_EDITABLE(entry), GTK_SIDE_SOME(NAMES));
    GtkWidget* dd = find_type(dialog, GTK_TYPE_DROP_DOWN);
    if (gtk_side_pick(2) && n_folders > 0) gtk_drop_down_set_selected(GTK_DROP_DOWN(dd), (guint)gtk_side_pick(n_folders));
    GtkWidget* check = find_type(dialog, GTK_TYPE_CHECK_BUTTON);
    for (gint t = gtk_side_pick(3); t > 0; t--) {
        if (gtk_widget_get_sensitive(check)) {
            gtk_check_button_set_active(GTK_CHECK_BUTTON(check), !gtk_check_button_get_active(GTK_CHECK_BUTTON(check)));
        }
        g_string_append_printf(events, "[toggled %d hint '%s']", gtk_check_button_get_active(GTK_CHECK_BUTTON(check)),
                               hint_text(dialog));
    }
    g_string_append_printf(events, "[answer %d]", answer);
    switch (answer) {
    case 0: app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK); break;
    case 1: app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL); break;
    case 2: { /* the Save button clicked (Enter in the name depends on the window's focus here: the unit test) */
        GtkWidget* save = find_button(dialog, "_Save");
        if (save != NULL) g_signal_emit_by_name(save, "clicked");
        activated = TRUE;
        return G_SOURCE_CONTINUE;
    }
    default: app_dialog_dismiss_top(GTK_WINDOW(win)); break;
    }
    return G_SOURCE_REMOVE;
}

/* GTK's debug messages of its rendering (a symbolic icon drawn with a mask)
 * come at the frames' own times: left out of what is compared */
static void drop_debug_log(void) {
    static GRegex* debug;
    if (debug == NULL) debug = g_regex_new("\\[log 128 [^\\]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(debug, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}

static const gchar* const FOLDERS[] = {"/tmp", "/home/me/Pictures", "/a b/ç", "", NULL, NULL};
static const gchar* const SOME[] = {"10M", "7d", "c, h", "*.o", "", "x", NULL, NULL, NULL};

static void random_criteria(void) {
    saved_deep_search_init(&criteria);
    criteria.folder = (gchar*)GTK_SIDE_SOME(FOLDERS);
    criteria.use_current_folder = criteria.folder == NULL || gtk_side_pick(4) == 0;
    criteria.name = (gchar*)GTK_SIDE_SOME(SOME);
    criteria.family = gtk_side_pick(3) == 0 ? gtk_side_pick(5) : -1;
    criteria.extensions = criteria.family < 0 ? (gchar*)GTK_SIDE_SOME(SOME) : NULL;
    criteria.content = (gchar*)GTK_SIDE_SOME(SOME);
    criteria.content_opts.match_case = gtk_side_pick(2);
    criteria.content_opts.whole_word = gtk_side_pick(2);
    criteria.content_opts.regex = gtk_side_pick(2);
    criteria.kind = gtk_side_pick(3);
    criteria.min_size = (gchar*)GTK_SIDE_SOME(SOME);
    criteria.max_size = (gchar*)GTK_SIDE_SOME(SOME);
    criteria.after = (gchar*)GTK_SIDE_SOME(SOME);
    criteria.before = (gchar*)GTK_SIDE_SOME(SOME);
    criteria.exclude = (gchar*)GTK_SIDE_SOME(SOME);
    criteria.depth = gtk_side_pick(2) ? "2" : NULL;
    criteria.hidden = gtk_side_pick(2);
    criteria.one_filesystem = gtk_side_pick(2);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    gchar* config = app_config_dir();
    gchar* searches = g_build_filename(config, "searches", NULL);
    /* The run's own configuration only (DIFF_SIDE alone does not set XDG_*):
     * searches is removed and made a file */
    if (!g_str_has_prefix(config, gtk_side_dir) || strstr(config, "XDG_CONFIG_HOME") == NULL) {
        g_error("the configuration %s is not the run's: set XDG_CONFIG_HOME under DIFF_DIR", config);
    }
    g_mkdir_with_parents(config, 0700);
    GPtrArray* ids = g_ptr_array_new_with_free_func(g_free); /* searches saved by the harness */
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 800, 600);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(gtk_label_new("explorer")));
        app->window = GTK_WINDOW(win);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 20);
        /* The searches folder a file: saves fail */
        gboolean broken = gtk_side_pick(5) == 0;
        gtk_side_remove_tree(searches);
        if (broken) g_file_set_contents(searches, "not a folder", -1, NULL);
        gint steps = 3 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(events, 0);
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(10);
            if (what < 5) {
                loaded = gtk_side_pick(8) != 0;
                has_tab = gtk_side_pick(8) != 0;
                n_folders = 1 + gtk_side_pick(4);
                def_folder = (guint)gtk_side_pick(n_folders);
                answer = gtk_side_pick(5) == 0 ? 1 + gtk_side_pick(3) : 0;
                random_criteria();
                g_string_append_printf(s, "save loaded %d tab %d folders %d/%u broken %d criteria", loaded, has_tab,
                                       n_folders, def_folder, broken);
                saved_text(s, &criteria);
                guint id = g_timeout_add(5, drive, NULL);
                CALL(deep_search_bookmark_save)(app);
                GSource* left = g_main_context_find_source_by_id(NULL, id); /* not run: no dialog */
                if (left != NULL) g_source_destroy(left);
                activated = FALSE;
                const gchar* notice = app_notice_get(app, NULL, NULL);
                g_string_append_printf(s, "\nnotice %s", notice != NULL ? notice : "(none)");
            } else if (what < 8) {
                /* A search saved here, opened */
                gchar* id = deep_search_store_new_id();
                gchar* path = deep_search_store_path(id);
                random_criteria();
                gboolean ok = !broken && deep_search_store_save(&criteria, path, NULL);
                gboolean gone = gtk_side_pick(5) == 0;
                if (gone) g_unlink(path);
                g_string_append_printf(s, "open saved %d gone %d", ok, gone);
                app->deep_search_open_target = deep_search_target_make(id);
                CALL(deep_search_bookmark_open)(app);
                g_free(path);
                g_ptr_array_add(ids, id);
            } else if (what == 8) {
                static const gchar* const TARGETS[] = {"lookinfiles-search://", "lookinfiles-search://../x",
                                                       "lookinfiles-search://ABC", "/tmp/x", "", NULL};
                const gchar* t = GTK_SIDE_SOME(TARGETS);
                g_string_append_printf(s, "open %s", t != NULL ? t : "NULL");
                app->deep_search_open_target = g_strdup(t);
                CALL(deep_search_bookmark_open)(app);
            } else {
                g_string_append(s, "open NULL app");
                CALL(deep_search_bookmark_open)(NULL);
            }
            g_string_append_printf(s, "\ntarget left %d\nevents %s", app->deep_search_open_target != NULL,
                                   events->str);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            drop_debug_log();
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
            g_clear_pointer(&app->deep_search_open_target, g_free);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        app_events_free(app);
        g_free(app);
    }
    g_ptr_array_unref(ids);
    g_free(searches);
    g_free(config);
}

int main(int argc, char** argv) {
    /* Each side its own configuration (both sides run at once: one would
     * remove the searches of the other), set before GTK reads it */
    const gchar* side = g_getenv("DIFF_SIDE");
    const gchar* config = g_getenv("XDG_CONFIG_HOME");
    if (side != NULL && config != NULL) {
        gchar* own = g_strdup_printf("%s/side%s", config, side);
        g_mkdir_with_parents(own, 0700);
        g_setenv("XDG_CONFIG_HOME", own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "deep_search_bookmark", run);
}
