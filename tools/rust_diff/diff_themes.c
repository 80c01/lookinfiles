/* Differential test of themes (tools/rust_difftest.sh src/chrome/themes.c),
 * on the frame of gtk_side.h. theme_store, palette, fonts, icon sets and
 * the dialogs are Rust on both sides; each side has its own HOME and
 * configuration folders (theme.ini, themes/).
 *
 * One application window (dialogs on its overlay). First the calls with no
 * application, then fixed cases (the current theme's file renamed:
 * applied and remembered; zoom at the size bounds; a theme from each image;
 * a user's theme deleted, refused then confirmed). Each round writes the
 * user's themes (valid ones, one inheriting, one with fonts, one that does
 * not parse), maybe theme.ini
 * (a theme, fonts, sizes, nothing), then random steps: themes_apply() of a
 * bundled, a user's or a missing theme, remembered or not;
 * themes_zoom(-1 / 0 / +1); themes_refresh() (dark or light, with or
 * without the application); the current theme's file rewritten (its
 * colours, its name, broken, removed) and themes_on_files_changed() (the
 * error dialog shown at idle is closed and noted); a user's file written
 * or removed behind its back; an Appearance page session: the page made on
 * a dialog, then page steps (a row selected or none, a row activated, a
 * size changed, a family typed (valid, invalid, empty) with the pause or
 * flushed by a response, a page button clicked, themes_page_handle() of each response with
 * the dialogs it opens answered (Save As: a new name, a bundled name, an
 * empty one, cancelled; From Image: an image, a dark one, a file that is not
 * one, an empty path, cancelled; Delete: yes or no), themes_page_focus()), then
 * themes_page_finish() (kept or not) and themes_page_free(). Compared after
 * each step: the theme shown, every palette colour, the fonts, the icon
 * set, gtk-application-prefer-dark-theme, theme.ini, the user's theme
 * files, the events, the dialogs seen (title and text), the files opened
 * (the editor's open hook), the responses of the page's dialog, the
 * page's widget tree, the messages logged; HOME and the configuration
 * folders masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/themes.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "theme/fonts.h"
#include "theme/palette.h"
#include "theme/theme_store.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <utime.h>

gboolean c_themes_apply(AppData* app, const gchar* name, gboolean remember, GError** error);
const gchar* c_themes_current_name(void);
void c_themes_refresh(AppData* app, gboolean dark);
void c_themes_zoom(AppData* app, gint delta);
void c_themes_on_files_changed(AppData* app);
ThemesPage* c_themes_page_new(AppData* app, AppDialog* dialog);
GtkWidget* c_themes_page_widget(ThemesPage* page);
GtkWidget* c_themes_page_focus(ThemesPage* page);
gboolean c_themes_page_handle(ThemesPage* page, gint response, gboolean* close);
void c_themes_page_finish(ThemesPage* page, gboolean keep);
void c_themes_page_free(ThemesPage* page);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GString* calls;
static gchar* home;
static gchar* udir;
static gchar* image;
static gchar* dark_image;
static ThemesPage* page;
static GtkWidget* page_dialog;
static GtkWidget* page_widget;
/* How the next dialogs are answered: 0 cancel, else OK with answer_text */
static gint answer_ok;
static const gchar* answer_text;
static const gchar* answer_path;
static gint answer_confirm;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(text);
    g_string_replace(s, g_getenv("XDG_CONFIG_HOME"), "$CONFIG", 0);
    g_string_replace(s, g_getenv("XDG_DATA_HOME"), "$DATA", 0);
    g_string_replace(s, home, "~", 0);
    return g_string_free(s, FALSE);
}

/* ---- the state ----------------------------------------------------------- */

static void on_git(AppData* a) {
    (void)a;
    g_string_append(calls, "[git]");
}
static void on_files(AppData* a) {
    (void)a;
    g_string_append(calls, "[files]");
}
static void on_stale(AppData* a) {
    (void)a;
    g_string_append(calls, "[stale]");
}

static gboolean open_hook(AppData* a, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)a;
    gchar* f = masked(full);
    g_string_append_printf(calls, "[open %s %s %d]", name, f, dedicated);
    g_free(f);
    return TRUE;
}

static void on_page_response(AppDialog* d, gint response, gpointer data) {
    (void)d;
    (void)data;
    g_string_append_printf(calls, "[page response %d]", response);
}

/* The topmost dialog shown on the window */
static GtkWidget* top_dialog(void) {
    GtkWidget* top = NULL;
    GtkWidget* root = gtk_window_get_child(GTK_WINDOW(win));
    for (gint i = 0; i < widget_dump_count(root, APP_TYPE_DIALOG); i++) {
        GtkWidget* d = widget_dump_nth(root, APP_TYPE_DIALOG, i);
        if (gtk_widget_get_visible(d)) top = d;
    }
    return top;
}

/* A dialog shown: its labels noted, answered as planned */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = top_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    g_string_append(calls, "[dialog");
    for (gint i = 0; i < widget_dump_count(dialog, GTK_TYPE_LABEL); i++) {
        GtkWidget* l = widget_dump_nth(dialog, GTK_TYPE_LABEL, i);
        if (!gtk_widget_get_visible(l) || GTK_IS_BUTTON(gtk_widget_get_parent(l))) continue;
        gchar* t = masked(gtk_label_get_text(GTK_LABEL(l)));
        g_string_append_printf(calls, " '%s'", t);
        g_free(t);
    }
    gint entries = widget_dump_count(dialog, GTK_TYPE_ENTRY);
    for (gint i = 0; i < entries; i++) {
        gchar* t = masked(gtk_editable_get_text(GTK_EDITABLE(widget_dump_nth(dialog, GTK_TYPE_ENTRY, i))));
        g_string_append_printf(calls, " entry '%s'", t);
        g_free(t);
    }
    gint response = APP_RESPONSE_CLOSE;
    if (app_dialog_get_widget_for_response(APP_DIALOG(dialog), APP_RESPONSE_OK) != NULL) {
        if (entries == 1) {
            if (answer_ok) gtk_editable_set_text(GTK_EDITABLE(widget_dump_nth(dialog, GTK_TYPE_ENTRY, 0)), answer_text);
            response = answer_ok ? APP_RESPONSE_OK : APP_RESPONSE_CANCEL;
        } else if (entries == 2) {
            if (answer_ok && answer_path != NULL) {
                gtk_editable_set_text(GTK_EDITABLE(widget_dump_nth(dialog, GTK_TYPE_ENTRY, 0)), answer_path);
            }
            if (answer_ok && answer_text != NULL) {
                gtk_editable_set_text(GTK_EDITABLE(widget_dump_nth(dialog, GTK_TYPE_ENTRY, 1)), answer_text);
            }
            response = answer_ok ? APP_RESPONSE_OK : APP_RESPONSE_CANCEL;
        } else {
            response = answer_confirm ? APP_RESPONSE_OK : APP_RESPONSE_CANCEL;
        }
    }
    g_string_append_printf(calls, " -> %d]", response);
    app_dialog_response(APP_DIALOG(dialog), response);
    return G_SOURCE_CONTINUE;
}

static void dump_file(GString* s, const gchar* label, const gchar* path) {
    gchar* text = NULL;
    if (g_file_get_contents(path, &text, NULL, NULL)) {
        gchar* m = masked(text);
        g_string_append_printf(s, "\n-- %s:\n%s", label, m);
        g_free(m);
    } else {
        g_string_append_printf(s, "\n-- %s: none", label);
    }
    g_free(text);
}

static gint compare_names(gconstpointer a, gconstpointer b) {
    return g_strcmp0(*(const gchar* const*)a, *(const gchar* const*)b);
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gboolean dark = FALSE;
    g_object_get(gtk_settings_get_default(), "gtk-application-prefer-dark-theme", &dark, NULL);
    g_string_append_printf(s, "current '%s' icons %s dark %d fonts '%s' %d '%s' %d", CALL(themes_current_name)(),
                           theme_store_icon_set(), dark, fonts_family(FONT_UI), fonts_size(FONT_UI),
                           fonts_family(FONT_CODE), fonts_size(FONT_CODE));
    g_string_append(s, "\npalette");
    for (gint r = 0; r < PAL_COUNT; r++) g_string_append_printf(s, " %s", palette_color((PaletteRole)r));
    gchar* choice = theme_store_choice_path();
    dump_file(s, "theme.ini", choice);
    g_free(choice);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    GDir* dir = g_dir_open(udir, 0, NULL);
    for (const gchar* n; dir != NULL && (n = g_dir_read_name(dir)) != NULL;) g_ptr_array_add(names, g_strdup(n));
    if (dir != NULL) g_dir_close(dir);
    g_ptr_array_sort(names, compare_names);
    for (guint i = 0; i < names->len; i++) {
        gchar* p = g_build_filename(udir, names->pdata[i], NULL);
        dump_file(s, names->pdata[i], p);
        g_free(p);
    }
    g_ptr_array_unref(names);
    if (page != NULL) {
        gchar* d = masked(widget_dump(page_widget));
        g_string_append_printf(s, "\npage:\n%s", d);
        g_free(d);
    }
    return g_string_free(s, FALSE);
}

static void record(const gchar* label, GString* r) {
    gtk_side_settle_for(win, 300);
    gchar* s = state(NULL);
    g_string_append_printf(r, "\n%s\ncalls %s", s, calls->str);
    g_free(s);
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
    gtk_side_record(label, r->str);
    g_string_truncate(calls, 0);
}

/* ---- the files ----------------------------------------------------------- */

static void set_time(const gchar* path) {
    static time_t next = 1000000000;
    struct utimbuf t = {next, next};
    next += 100;
    utime(path, &t);
}

static void write_theme(const gchar* file, const gchar* text) {
    gchar* p = g_build_filename(udir, file, NULL);
    g_mkdir_with_parents(udir, 0700);
    if (text == NULL) {
        g_remove(p);
    } else {
        g_file_set_contents(p, text, -1, NULL);
        set_time(p);
    }
    g_free(p);
}

static const gchar* const USER_THEMES[][2] = {
    {"mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#fafafa\nfg_text=#202020\naccent=#aa3300\n"},
    {"child.ini", "[Theme]\nname=Child\ninherits=Light Modern\n[Colors]\nsyn_keyword=#ff00ff\n"},
    {"fonts.ini", "[Theme]\nname=With Fonts\ndark=true\nicons=default\n[Fonts]\nui=Sans\nui_size=15\ncode=Monospace\n"
                  "code_size=11\n[Colors]\nbg_view=#101820\n"},
    {"broken.ini", "[Theme]\nname=Broken\n[Colors]\nbg_view=not a colour\n"},
};

static const gchar* const EDITS[] = {
    "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#eeeeee\nsyn_string=#008800\n",
    "[Theme]\nname=Mine Renamed\ndark=true\n[Colors]\nbg_view=#111111\n",
    "[Theme]\nname=Mine\n[Colors]\nbg_view=#zzzzzz\n",
    "[Theme\nnot an ini",
    NULL,
};

static const gchar* const CHOICES[] = {
    NULL,
    "[Theme]\ncurrent=Mine\n",
    "[Theme]\ncurrent=High Contrast Dark\n[Fonts]\nui_size=14\n",
    "[Theme]\ncurrent=With Fonts\n[Fonts]\ncode=Monospace\ncode_size=20\n",
    "[Theme]\ncurrent=Nowhere\n",
    "[Theme]\ncurrent=Dark Modern\n[Fonts]\nui_size=72\ncode_size=6\n",
};

static void write_choice(GString* r) {
    gint k = gtk_side_pick(G_N_ELEMENTS(CHOICES));
    gchar* p = theme_store_choice_path();
    gchar* d = g_path_get_dirname(p);
    g_mkdir_with_parents(d, 0700);
    if (CHOICES[k] == NULL) g_remove(p);
    else g_file_set_contents(p, CHOICES[k], -1, NULL);
    g_string_append_printf(r, " theme.ini %d", k);
    g_free(d);
    g_free(p);
}

/* ---- the steps ----------------------------------------------------------- */

static const gchar* const NAMES[] = {"Dark Modern", "Light Modern", "High Contrast Dark", "1980s Text Mode",
                                     "Light Modern", "Dark LightRed", "Mine", "Mine Renamed", "Child",
                                     "With Fonts", "Broken", "Nowhere", "", "Mine (mine)"};

static void apply(GString* r) {
    const gchar* name = GTK_SIDE_SOME(NAMES);
    gboolean remember = gtk_side_pick(2);
    GError* error = NULL;
    gboolean ok = CALL(themes_apply)(app, name, remember, &error);
    g_string_append_printf(r, " apply '%s' remember %d -> %d %s", name, remember, ok,
                           error != NULL ? error->message : "");
    g_clear_error(&error);
}

static void zoom(GString* r) {
    gint delta = gtk_side_pick(3) - 1;
    g_string_append_printf(r, " zoom %d", delta);
    CALL(themes_zoom)(app, delta);
}

static void refresh(GString* r) {
    gboolean dark = gtk_side_pick(2);
    gboolean with_app = gtk_side_pick(3) > 0;
    g_string_append_printf(r, " refresh dark %d app %d", dark, with_app);
    CALL(themes_refresh)(with_app ? app : NULL, dark);
}

static void edit_current(GString* r) {
    gint k = gtk_side_pick(G_N_ELEMENTS(EDITS));
    g_string_append_printf(r, " mine.ini edit %d, files changed", k);
    write_theme("mine.ini", EDITS[k]);
    CALL(themes_on_files_changed)(app);
    gtk_side_wait(win, 200); /* the error dialog at idle */
    if (gtk_side_pick(3) == 0) {
        g_string_append(r, ", again");
        CALL(themes_on_files_changed)(app);
    }
}

static void touch_user(GString* r) {
    gint k = gtk_side_pick(G_N_ELEMENTS(USER_THEMES));
    gboolean remove = gtk_side_pick(3) == 0;
    g_string_append_printf(r, " %s %s", USER_THEMES[k][0], remove ? "removed" : "written");
    write_theme(USER_THEMES[k][0], remove ? NULL : USER_THEMES[k][1]);
}

/* ---- the Appearance page ------------------------------------------------- */

static GtkListBox* page_list(void) {
    return GTK_LIST_BOX(widget_dump_nth(page_widget, GTK_TYPE_LIST_BOX, 0));
}

static gint n_rows(void) {
    gint n = 0;
    while (gtk_list_box_get_row_at_index(page_list(), n) != NULL) n++;
    return n;
}

static void page_select(GString* r) {
    gint n = n_rows();
    gint k = gtk_side_pick(n + 1) - 1;
    g_string_append_printf(r, " select %d", k);
    if (k < 0) gtk_list_box_unselect_all(page_list());
    else gtk_list_box_select_row(page_list(), gtk_list_box_get_row_at_index(page_list(), k));
}

static void page_activate(GString* r) {
    gint n = n_rows();
    gint k = gtk_side_pick(n);
    g_string_append_printf(r, " activate %d", k);
    g_signal_emit_by_name(page_list(), "row-activated", gtk_list_box_get_row_at_index(page_list(), k));
}

static void page_size(GString* r) {
    gint k = gtk_side_pick(2);
    static const gint SIZES[] = {6, 9, 13, 14, 20, 72};
    gint size = SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))];
    g_string_append_printf(r, " size %d = %d", k, size);
    gtk_spin_button_set_value(GTK_SPIN_BUTTON(widget_dump_nth(page_widget, GTK_TYPE_SPIN_BUTTON, k)), size);
}

static void page_family(GString* r) {
    static const gchar* const FAMILIES[] = {"Monospace", "Sans", "No Such Font Xyz", "Bad;Font{", "", "  Serif  ",
                                            "Sans, Monospace"};
    gint k = gtk_side_pick(2);
    const gchar* f = GTK_SIDE_SOME(FAMILIES);
    gboolean pause = gtk_side_pick(2);
    g_string_append_printf(r, " family %d = '%s' pause %d", k, f, pause);
    GtkWidget* entry = NULL;
    gint seen = 0;
    for (gint i = 0; i < widget_dump_count(page_widget, GTK_TYPE_ENTRY); i++) {
        GtkWidget* e = widget_dump_nth(page_widget, GTK_TYPE_ENTRY, i);
        if (GTK_IS_SPIN_BUTTON(gtk_widget_get_parent(e)) || GTK_IS_SPIN_BUTTON(e)) continue;
        if (seen++ == k) entry = e;
    }
    gtk_editable_set_text(GTK_EDITABLE(entry), f);
    if (pause) {
        gtk_side_wait(win, 700);
    } else {
        /* Applied before any response acts (else when the 500 ms timer
         * fires, which the machine decides) */
        gboolean close = 7;
        g_string_append_printf(r, " handle 20 -> %d", CALL(themes_page_handle)(page, 20, &close));
    }
}

static void plan_answers(GString* r) {
    static const gchar* const ANSWERS[] = {"Saved One", "Dark Modern", "", "Mine", "Img Theme", "  Spaced  "};
    answer_ok = gtk_side_pick(4) > 0;
    answer_text = GTK_SIDE_SOME(ANSWERS);
    gint p = gtk_side_pick(5);
    answer_path = p == 0 ? image : p == 1 ? "/nonexistent/x.png" : p == 2 ? "" : p == 3 ? NULL : dark_image;
    answer_confirm = gtk_side_pick(2);
    g_string_append_printf(r, " answers ok %d '%s' path %d confirm %d", answer_ok, answer_text, p, answer_confirm);
}

static void page_button(GString* r) {
    gint n = 0;
    for (gint i = 0; i < widget_dump_count(page_widget, GTK_TYPE_BUTTON); i++) {
        GtkWidget* b = widget_dump_nth(page_widget, GTK_TYPE_BUTTON, i);
        if (g_object_get_data(G_OBJECT(b), "response") != NULL) n++;
    }
    gint k = gtk_side_pick(n);
    for (gint i = 0, seen = 0; i < widget_dump_count(page_widget, GTK_TYPE_BUTTON); i++) {
        GtkWidget* b = widget_dump_nth(page_widget, GTK_TYPE_BUTTON, i);
        if (g_object_get_data(G_OBJECT(b), "response") != NULL && seen++ == k) {
            g_string_append_printf(r, " button %d", k);
            g_signal_emit_by_name(b, "clicked");
        }
    }
}

static gboolean page_handle(GString* r) {
    static const gint RESPONSES[] = {THEMES_RESPONSE_SAVE_AS, THEMES_RESPONSE_EDIT, THEMES_RESPONSE_DELETE,
                                     THEMES_RESPONSE_FROM_IMAGE, APP_RESPONSE_OK, 20};
    gint resp = RESPONSES[gtk_side_pick(G_N_ELEMENTS(RESPONSES))];
    plan_answers(r);
    gboolean close = 7;
    gboolean ok = CALL(themes_page_handle)(page, resp, &close);
    g_string_append_printf(r, " handle %d -> %d close %d", resp, ok, close);
    return close;
}

static void page_focus(GString* r) {
    GtkWidget* f = CALL(themes_page_focus)(page);
    gint index = GTK_IS_LIST_BOX_ROW(f) ? gtk_list_box_row_get_index(GTK_LIST_BOX_ROW(f)) : -1;
    g_string_append_printf(r, " focus %s %d", G_OBJECT_TYPE_NAME(f), index);
}

static void page_session(guint round) {
    GString* r = g_string_new(NULL);
    g_string_append_printf(r, "round %u page:", round);
    page_dialog = app_dialog_new("Preferences", app->window, "_Cancel", APP_RESPONSE_CANCEL, "_Apply",
                                 APP_RESPONSE_OK, NULL);
    g_signal_connect(page_dialog, "response", G_CALLBACK(on_page_response), NULL);
    page = CALL(themes_page_new)(app, APP_DIALOG(page_dialog));
    page_widget = CALL(themes_page_widget)(page);
    gtk_box_append(GTK_BOX(app_dialog_get_content_area(APP_DIALOG(page_dialog))), page_widget);
    page_focus(r);
    record("page", r);
    g_string_free(r, TRUE);
    gint steps = 2 + gtk_side_pick(8);
    gboolean close = FALSE;
    for (gint i = 0; i < steps && !close; i++) {
        r = g_string_new(NULL);
        gint what = gtk_side_pick(8);
        g_string_append_printf(r, "round %u page step %d:", round, what);
        switch (what) {
        case 0: case 1: page_select(r); break;
        case 2: page_activate(r); break;
        case 3: page_size(r); break;
        case 4: page_family(r); break;
        case 5: page_button(r); break;
        default: close = page_handle(r); break;
        }
        page_focus(r);
        record("page step", r);
        g_string_free(r, TRUE);
    }
    r = g_string_new(NULL);
    gboolean keep = close || gtk_side_pick(2);
    g_string_append_printf(r, "round %u page finish keep %d, free", round, keep);
    CALL(themes_page_finish)(page, keep);
    app_dialog_destroy(APP_DIALOG(page_dialog));
    CALL(themes_page_free)(page);
    page = NULL;
    record("page end", r);
    g_string_free(r, TRUE);
}

static GtkWidget* window_new(void) {
    app = g_new0(AppData, 1);
    app->num_workspaces = 1;
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    GtkWidget* w = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w), 700, 500);
    gtk_window_set_child(GTK_WINDOW(w), app_dialog_window_overlay_new(app->text_view));
    gtk_window_present(GTK_WINDOW(w));
    app->window = GTK_WINDOW(w);
    return w;
}

/* A light image (a theme with dark=false), and a dark one (dark=true) */
static gchar* make_image(const gchar* name, gboolean dark) {
    gchar* path = g_build_filename(home, name, NULL);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 40, 30);
    guchar* px = gdk_pixbuf_get_pixels(pb);
    gint stride = gdk_pixbuf_get_rowstride(pb);
    for (gint y = 0; y < 30; y++) {
        for (gint x = 0; x < 40; x++) {
            guchar* p = px + y * stride + x * 3;
            gint v[3] = {x * 6, y < 15 ? 30 : 200, 120 + y * 3};
            for (gint c = 0; c < 3; c++) p[c] = (guchar)(dark ? v[c] / 8 : 255 - v[c] / 8);
        }
    }
    gdk_pixbuf_save(pb, path, "png", NULL, NULL);
    g_object_unref(pb);
    return path;
}

/* Whatever the seed: a renamed theme file of the current theme applied and
 * remembered; zoom at the size bounds */
static void fixed_cases(void) {
    GString* r = g_string_new("fixed: Mine applied, not remembered");
    write_theme("mine.ini", USER_THEMES[0][1]);
    gboolean ok = CALL(themes_apply)(app, "Mine", FALSE, NULL);
    g_string_append_printf(r, " -> %d", ok);
    record("fixed", r);
    g_string_free(r, TRUE);
    r = g_string_new("fixed: mine.ini renamed, files changed");
    write_theme("mine.ini", EDITS[1]);
    CALL(themes_on_files_changed)(app);
    record("fixed", r);
    g_string_free(r, TRUE);
    gchar* p = theme_store_choice_path();
    for (gint delta = -1; delta <= 1; delta += 2) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "fixed: sizes at the bounds, zoom %d", delta);
        g_file_set_contents(p, CHOICES[G_N_ELEMENTS(CHOICES) - 1], -1, NULL);
        CALL(themes_zoom)(app, delta);
        record("fixed", r);
        g_string_free(r, TRUE);
    }
    g_free(p);
    /* A theme from each image (the dark one: dark=true) */
    for (gint dark = 0; dark < 2; dark++) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "fixed: theme from the %s image", dark ? "dark" : "light");
        page_dialog = app_dialog_new("Preferences", app->window, "_Cancel", APP_RESPONSE_CANCEL, "_Apply",
                                     APP_RESPONSE_OK, NULL);
        g_signal_connect(page_dialog, "response", G_CALLBACK(on_page_response), NULL);
        page = CALL(themes_page_new)(app, APP_DIALOG(page_dialog));
        page_widget = CALL(themes_page_widget)(page);
        gtk_box_append(GTK_BOX(app_dialog_get_content_area(APP_DIALOG(page_dialog))), page_widget);
        answer_ok = TRUE;
        answer_text = dark ? "Dark Img" : "Light Img";
        answer_path = dark ? dark_image : image;
        gboolean close = FALSE;
        g_string_append_printf(r, " handle -> %d", CALL(themes_page_handle)(page, THEMES_RESPONSE_FROM_IMAGE, &close));
        CALL(themes_page_finish)(page, FALSE);
        app_dialog_destroy(APP_DIALOG(page_dialog));
        CALL(themes_page_free)(page);
        page = NULL;
        record("fixed", r);
        g_string_free(r, TRUE);
    }
    /* Delete of a user's theme: refused, then confirmed */
    page_dialog = app_dialog_new("Preferences", app->window, "_Cancel", APP_RESPONSE_CANCEL, "_Apply",
                                 APP_RESPONSE_OK, NULL);
    g_signal_connect(page_dialog, "response", G_CALLBACK(on_page_response), NULL);
    page = CALL(themes_page_new)(app, APP_DIALOG(page_dialog));
    page_widget = CALL(themes_page_widget)(page);
    gtk_box_append(GTK_BOX(app_dialog_get_content_area(APP_DIALOG(page_dialog))), page_widget);
    for (gint confirm = 0; confirm < 2; confirm++) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "fixed: Light Img deleted, confirm %d", confirm);
        for (gint i = 0;; i++) {
            GtkListBoxRow* row = gtk_list_box_get_row_at_index(page_list(), i);
            if (row == NULL) break;
            GtkWidget* child = gtk_list_box_row_get_child(row);
            if (child != NULL && g_strcmp0(g_object_get_data(G_OBJECT(child), "theme-name"), "Light Img") == 0)
                gtk_list_box_select_row(page_list(), row);
        }
        answer_confirm = confirm;
        gboolean close = FALSE;
        g_string_append_printf(r, " handle -> %d", CALL(themes_page_handle)(page, THEMES_RESPONSE_DELETE, &close));
        record("fixed", r);
        g_string_free(r, TRUE);
    }
    CALL(themes_page_finish)(page, FALSE);
    app_dialog_destroy(APP_DIALOG(page_dialog));
    CALL(themes_page_free)(page);
    page = NULL;
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    udir = theme_store_user_dir();
    calls = g_string_new(NULL);
    image = make_image("pic.png", FALSE);
    dark_image = make_image("dark.png", TRUE);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    editor_set_open_hook(open_hook);

    /* No application */
    GString* r = g_string_new("no app:");
    g_string_append_printf(r, " current '%s'", CALL(themes_current_name)());
    CALL(themes_refresh)(NULL, FALSE);
    GError* error = NULL;
    g_string_append_printf(r, " apply -> %d", CALL(themes_apply)(NULL, "Light Modern", FALSE, &error));
    g_clear_error(&error);
    gtk_side_record("no app", r->str);
    g_string_free(r, TRUE);

    win = window_new();
    app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, on_git);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    gtk_side_set_state(state, NULL);
    guint drive_id = g_timeout_add(10, drive, NULL);
    fixed_cases();
    for (guint round = 0; round < rounds; round++) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "round %u:", round);
        for (guint i = 0; i < G_N_ELEMENTS(USER_THEMES); i++) {
            gboolean present = gtk_side_pick(4) > 0;
            write_theme(USER_THEMES[i][0], present ? USER_THEMES[i][1] : NULL);
            g_string_append_printf(r, " %s %d", USER_THEMES[i][0], present);
        }
        if (gtk_side_pick(2)) write_choice(r);
        record("round", r);
        g_string_free(r, TRUE);
        gint steps = 3 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            if (what >= 8) {
                page_session(round);
                continue;
            }
            r = g_string_new(NULL);
            g_string_append_printf(r, "round %u step %d:", round, what);
            switch (what) {
            case 0: case 1: apply(r); break;
            case 2: zoom(r); break;
            case 3: refresh(r); break;
            case 4: edit_current(r); break;
            case 5: touch_user(r); break;
            case 6: write_choice(r); break;
            default: {
                GError* e = NULL;
                gboolean ok = CALL(themes_apply)(app, "Mine", TRUE, &e);
                g_string_append_printf(r, " apply Mine -> %d %s", ok, e != NULL ? e->message : "");
                g_clear_error(&e);
                break;
            }
            }
            record("step", r);
            g_string_free(r, TRUE);
        }
    }
    g_source_remove(drive_id);
}

int main(int argc, char** argv) {
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "themes", run);
}
