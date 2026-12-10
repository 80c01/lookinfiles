/* Differential test of bookmark_dialog (tools/rust_difftest.sh
 * src/explorer/bookmark_dialog.c), on the frame of gtk_side.h. folder_suggest,
 * icon_picker, the dialogs, session_store and deep_search_store are Rust on
 * both sides.
 *
 * Each round: a window with the dialogs' overlay, base_dir (home, a
 * subfolder, a relative one, another absolute folder, NULL). Random steps:
 * the three target helpers on random targets and texts (paths under HOME
 * and beside it, "~", URIs of several schemes, file:// URIs escaped or
 * not, saved workspace and search targets valid or not, white space with
 * \v and \f, "." and ".."); bookmark_message() with or without a cancel
 * label; bookmark_item_dialog() on a random spec (folder or link, remove
 * allowed, name, target, icon, folders and the selected one). A timeout
 * answers each dialog: its widgets dumped, then a name and a location
 * typed (blank too), the "Current Directory" button clicked, a folder and
 * an icon chosen, then OK, Cancel, Remove or dismissed (a refused OK
 * answered again, Cancel after three tries). Compared: the helpers'
 * results, the dialogs seen, the response and the outputs; HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/bookmark_dialog.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

gchar* c_bookmark_display_location(const gchar* target);
gchar* c_bookmark_normalize_target(const gchar* text, const gchar* base_dir);
gchar* c_bookmark_default_name(const gchar* target);
gboolean c_bookmark_message(AppData* app, const gchar* title, const gchar* message, const gchar* ok_label,
                            const gchar* cancel_label);
gint c_bookmark_item_dialog(AppData* app, const BookmarkDialogSpec* spec, gchar** out_name, gchar** out_target,
                            const gchar** out_icon, guint* out_folder);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* home;
static GString* events;
static GtkWidget* win;
static gint answer; /* 0 OK, 1 Cancel, 2 dismissed, 3 Remove */
static gint tries;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    gsize n = strlen(home);
    for (const gchar* p = text; *p != '\0';) {
        if (strncmp(p, home, n) == 0) {
            g_string_append(s, "<home>");
            p += n;
        } else {
            g_string_append_c(s, *p++);
        }
    }
    return g_string_free(s, FALSE);
}

static const gchar* const PIECES[] = {
    "~", "~/", "~/w", "~x", "/", "/tmp", "/etc/hosts", "a", "b/c", "..", ".", "./d", "../e", "//x", "/x/../y",
    "file:///tmp/a%20b", "file:///tmp/a b", "FILE:///etc", "file://host/x", "file:///%ZZ", "https://example.org/x",
    "http://", "http://user@h:8080/p?q#f", "sftp://srv/home", "ftp:/x", "mailto:a@b", "x://", "1http://a",
    "lookinfiles-session://0123abcd", "lookinfiles-session://ABCD", "lookinfiles-session://",
    "lookinfiles-search://deadbeef", "lookinfiles-search://zz", " ", "\t", "\v", "\f", "\n", "é", "a\\b", "C:\\x", "\\x",
};

/* A random target or typed text: pieces, a HOME prefix now and then */
static const gchar* const SAVED[] = {"lookinfiles-session://0123abcd", "lookinfiles-search://deadbeef",
                                     "lookinfiles-session://00", "lookinfiles-search://ABC"};

static gchar* some_text(void) {
    if (gtk_side_pick(8) == 0) return g_strdup(GTK_SIDE_SOME(SAVED)); /* a saved workspace or search as it is */
    GString* s = g_string_new(NULL);
    switch (gtk_side_pick(6)) {
    case 0: g_string_append(s, home); break;
    case 1: g_string_append_printf(s, "%s2", home); break;
    default: break;
    }
    gint n = 1 + gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        if (i > 0 && gtk_side_pick(2)) g_string_append_c(s, '/');
        g_string_append(s, GTK_SIDE_SOME(PIECES));
    }
    return g_string_free(s, FALSE);
}

static void append(GString* r, const gchar* what, gchar* value) {
    gchar* m = masked(value);
    g_string_append_printf(r, "\n%s '%s'", what, m);
    g_free(m);
    g_free(value);
}

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[64];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w)) found = w;
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 64; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

/* The window's focus is the entry's text, or in it */
static gboolean focus_in(GtkWidget* e) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(win));
    return f != NULL && (f == e || gtk_widget_is_ancestor(f, e));
}

static void dump_dialog(GtkWidget* dialog) {
    gchar* dump = widget_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "\n[dialog\n%s", m);
    g_free(m);
    g_free(dump);
    gint n = widget_dump_count(dialog, GTK_TYPE_ENTRY);
    for (gint i = 0; i < n; i++) {
        GtkWidget* e = widget_dump_nth(dialog, GTK_TYPE_ENTRY, i);
        gchar* t = masked(gtk_editable_get_text(GTK_EDITABLE(e)));
        const gchar* ph = gtk_entry_get_placeholder_text(GTK_ENTRY(e));
        g_string_append_printf(events, "\nentry '%s' error %d editable %d placeholder '%s' focus %d", t,
                               gtk_widget_has_css_class(e, "error"), gtk_editable_get_editable(GTK_EDITABLE(e)),
                               ph != NULL ? ph : "", focus_in(e));
        g_free(t);
    }
    GtkWidget* dd = widget_dump_nth(dialog, GTK_TYPE_DROP_DOWN, 0);
    if (dd != NULL) g_string_append_printf(events, "\ndrop-down %u", gtk_drop_down_get_selected(GTK_DROP_DOWN(dd)));
    gint nb = widget_dump_count(dialog, GTK_TYPE_BUTTON);
    for (gint i = 0; i < nb; i++) {
        GtkWidget* b = widget_dump_nth(dialog, GTK_TYPE_BUTTON, i);
        const gchar* tip = gtk_widget_get_tooltip_text(b);
        if (tip != NULL) {
            gchar* t = masked(tip);
            g_string_append_printf(events, "\nbutton %d tip '%s'", i, t);
            g_free(t);
        }
        if (GTK_IS_TOGGLE_BUTTON(b) && gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(b))) {
            g_string_append_printf(events, "\nbutton %d active", i);
        }
    }
    g_string_append(events, "]");
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gint64 end = g_get_monotonic_time() + 40000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    dump_dialog(dialog);
    gint ne = widget_dump_count(dialog, GTK_TYPE_ENTRY);
    for (gint i = 0; i < ne; i++) {
        GtkWidget* e = widget_dump_nth(dialog, GTK_TYPE_ENTRY, i);
        if (gtk_side_pick(3) != 0) continue;
        gchar* t = gtk_side_pick(4) == 0 ? g_strdup(GTK_SIDE_SOME(PIECES)) : some_text();
        gchar* m = masked(t);
        g_string_append_printf(events, "\ntyped %d '%s'", i, m);
        g_free(m);
        gtk_editable_set_text(GTK_EDITABLE(e), t);
        g_free(t);
    }
    gint nb = widget_dump_count(dialog, GTK_TYPE_BUTTON);
    for (gint i = 0; i < nb; i++) {
        GtkWidget* b = widget_dump_nth(dialog, GTK_TYPE_BUTTON, i);
        if (gtk_widget_get_tooltip_text(b) != NULL && gtk_side_pick(3) == 0) {
            g_string_append_printf(events, "\nclicked %d", i);
            g_signal_emit_by_name(b, "clicked");
        }
    }
    GtkWidget* grid = widget_dump_nth(dialog, GTK_TYPE_GRID, 0); /* the icon picker */
    gint nt = grid != NULL ? widget_dump_count(grid, GTK_TYPE_TOGGLE_BUTTON) : 0;
    if (nt > 0 && gtk_side_pick(3) == 0) {
        gint k = gtk_side_pick(nt);
        g_string_append_printf(events, "\nicon %d", k);
        gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(widget_dump_nth(grid, GTK_TYPE_TOGGLE_BUTTON, k)), TRUE);
    }
    GtkWidget* dd = widget_dump_nth(dialog, GTK_TYPE_DROP_DOWN, 0);
    if (dd != NULL && gtk_side_pick(3) == 0) {
        guint n = g_list_model_get_n_items(gtk_drop_down_get_model(GTK_DROP_DOWN(dd)));
        if (n > 0) {
            guint k = (guint)gtk_side_pick((gint)n);
            g_string_append_printf(events, "\nfolder %u", k);
            gtk_drop_down_set_selected(GTK_DROP_DOWN(dd), k);
        }
    }
    if (gtk_side_pick(4) == 0) {
        g_string_append(events, "\nafter typing:");
        dump_dialog(dialog);
    }
    tries++;
    gint a = tries > 3 ? 1 : answer;
    g_string_append_printf(events, "\nanswer %d", a);
    if (a == 0) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    else if (a == 1) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    else if (a == 3) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_REJECT);
    else app_dialog_dismiss_top(GTK_WINDOW(win));
    return G_SOURCE_CONTINUE;
}

static const gchar* const TITLES[] = {"Add Bookmark", "Edit", "", "Remove “x”?", "A <b>title</b> & more"};
static const gchar* const OKS[] = {"_Add", "_Save", "OK", "_Remove"};
static const gchar* const CANCELS[] = {"_Cancel", "No"};
static const gchar* const ICONS[] = {"folder", "star", "book", "heart", "nope"};
static const gchar* const FOLDERS[] = {"(top)", "Work", "Play", "été", "a/b"};

static void helpers(GString* r, const gchar* base) {
    gint n = 1 + gtk_side_pick(6);
    for (gint i = 0; i < n; i++) {
        gchar* t = gtk_side_pick(15) == 0 ? NULL : some_text();
        gchar* m = masked(t);
        g_string_append_printf(r, "\ntext '%s'", m);
        g_free(m);
        append(r, "display", CALL(bookmark_display_location)(t));
        append(r, "default", CALL(bookmark_default_name)(t));
        append(r, "normalize", CALL(bookmark_normalize_target)(t, base));
        gchar* b2 = gtk_side_pick(3) == 0 ? some_text() : NULL;
        append(r, "normalize2", CALL(bookmark_normalize_target)(t, b2));
        g_free(b2);
        g_free(t);
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    events = g_string_new(NULL);
    gchar* w = g_build_filename(home, "w", "sub", NULL);
    g_mkdir_with_parents(w, 0700);
    g_free(w);
    if (g_chdir(home) != 0) g_error("cannot enter HOME"); /* relative texts resolve in the side's own */
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 600);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(gtk_label_new("x")));
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        switch (gtk_side_pick(5)) {
        case 0: app->base_dir = NULL; break;
        case 1: app->base_dir = g_build_filename(home, "w", NULL); break;
        case 2: app->base_dir = g_strdup("rel/dir"); break;
        case 3: app->base_dir = g_strdup("/tmp"); break;
        default: app->base_dir = g_strdup(home); break;
        }
        gtk_side_set_state(NULL, NULL);
        gtk_side_wait(win, 50);
        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            gint what = gtk_side_pick(5);
            g_string_append_printf(r, "round %u step %d:", round, what);
            g_string_truncate(events, 0);
            answer = gtk_side_pick(2) == 0 ? 0 : gtk_side_pick(4);
            tries = 0;
            if (what <= 1) {
                helpers(r, app->base_dir);
            } else if (what == 2) {
                const gchar* title = GTK_SIDE_SOME(TITLES);
                const gchar* ok = GTK_SIDE_SOME(OKS);
                const gchar* cancel = gtk_side_pick(2) ? GTK_SIDE_SOME(CANCELS) : NULL;
                g_string_append_printf(r, " message '%s' '%s' '%s'", title, ok, cancel ? cancel : "(null)");
                guint id = g_timeout_add(10, drive, NULL);
                gboolean res = CALL(bookmark_message)(app, title, "Some message to <i>read</i>.", ok, cancel);
                g_source_remove(id);
                g_string_append_printf(r, " -> %d%s", res, events->str);
            } else {
                BookmarkDialogSpec spec = {0};
                spec.title = GTK_SIDE_SOME(TITLES);
                spec.ok_label = GTK_SIDE_SOME(OKS);
                spec.is_folder = gtk_side_pick(3) == 0;
                spec.allow_remove = gtk_side_pick(2);
                gchar* name = gtk_side_pick(3) == 0 ? NULL : some_text();
                gchar* target = gtk_side_pick(3) == 0 ? NULL : some_text();
                spec.name = name;
                spec.target = target;
                spec.icon = gtk_side_pick(3) == 0 ? NULL : GTK_SIDE_SOME(ICONS);
                gint nf = 1 + gtk_side_pick(5);
                const gchar* folders[6];
                for (gint k = 0; k < nf; k++) folders[k] = FOLDERS[k];
                folders[nf] = NULL;
                spec.folders = folders;
                spec.folder = (guint)gtk_side_pick(nf + 1);
                gchar* mn = masked(name);
                gchar* mt = masked(target);
                g_string_append_printf(r, " item '%s' ok '%s' folder %d remove %d name '%s' target '%s' icon %s nf %d sel %u",
                                       spec.title, spec.ok_label, spec.is_folder, spec.allow_remove, mn, mt,
                                       spec.icon ? spec.icon : "(null)", nf, spec.folder);
                g_free(mn);
                g_free(mt);
                gchar* out_name = (gchar*)"unset";
                gchar* out_target = (gchar*)"unset";
                const gchar* out_icon = "unset";
                guint out_folder = 999;
                guint id = g_timeout_add(10, drive, NULL);
                gint resp = CALL(bookmark_item_dialog)(app, &spec, &out_name, &out_target, &out_icon, &out_folder);
                g_source_remove(id);
                g_string_append_printf(r, " -> %d%s", resp, events->str);
                if (resp == APP_RESPONSE_OK) {
                    append(r, "name", out_name);
                    append(r, "target", out_target);
                    g_string_append_printf(r, "\nicon %s folder %u", out_icon ? out_icon : "(null)", out_folder);
                } else {
                    g_string_append_printf(r, "\nuntouched %d", g_strcmp0(out_name, "unset") == 0 &&
                                                                    g_strcmp0(out_target, "unset") == 0 &&
                                                                    g_strcmp0(out_icon, "unset") == 0 && out_folder == 999);
                }
                g_free(name);
                g_free(target);
            }
            gtk_side_wait(win, 20);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        win = NULL;
        g_free(app->base_dir);
        app_events_free(app);
        g_free(app);
        gtk_side_wait(NULL, 0);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "bookmark_dialog", run);
}
