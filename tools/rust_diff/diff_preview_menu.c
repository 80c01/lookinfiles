/* Differential test of preview_menu (tools/rust_difftest.sh
 * src/preview/preview_menu.c), on the frame of gtk_side.h.
 *
 * Each side makes a git work tree of its own (its folder shown as <repo>).
 * Each round: an AppData whose notebook's first page is the preview (a
 * text view in the tag bar's wrap, a minimap half the rounds) with a tab
 * label, preview_menu_attach() called (a notebook whose first page has no
 * label at times: nothing attached). Steps: the previewed file set (in a
 * git work tree, outside one, none), the text replaced (with headings for
 * the tag bar or without), a value path shown at the cursor or none, the
 * tag bar or the minimap toggled from outside, a right click on the tab
 * label (the gesture's "pressed" emitted; a row clicked at once at times),
 * a click on one of the menu's rows, the menu closed. Compared after each step: the tab label's widget
 * tree with its popovers, the gesture's button, the clipboard's text, the
 * tag bar shown, the minimap enabled, messages. (Whether the click is
 * claimed shows only with a pointer's own sequence: not compared.)
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_menu.h"
#include "preview/preview_location.h"
#include "preview/preview_state.h"
#include "preview/preview_tagbar.h"
#include "widgets/minimap.h"
#include "gtk_side.h"
#include "widget_dump.h"

void c_preview_menu_attach(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* label;
    GtkGesture* click;
} World;

static gchar* repo_file;
static const gchar* const POINTS[] = { "$", "$.a", "$.servers[2].host", "$.ü" };

static gchar* clipboard_text(GtkWidget* w) {
    GdkContentProvider* p = gdk_clipboard_get_content(gtk_widget_get_clipboard(w));
    if (p == NULL) return g_strdup("(none)");
    GValue v = G_VALUE_INIT;
    g_value_init(&v, G_TYPE_STRING);
    gchar* out = gdk_content_provider_get_value(p, &v, NULL) ? g_strdup(g_value_get_string(&v)) : g_strdup("(?)");
    g_value_unset(&v);
    return out;
}

/* The popover the last right click made, or NULL */
static GtkWidget* popover_of(World* w) {
    if (w->label == NULL) return NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(w->label); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

static gchar* state(gpointer data) {
    World* w = data;
    gchar* dump = w->label != NULL ? widget_dump(w->label) : g_strdup("(no tab label)");
    gchar* raw = clipboard_text(w->win);
    /* The work tree is the side's own: its folder not compared */
    gchar* sub_dir = g_path_get_dirname(repo_file);
    gchar* dir = g_path_get_dirname(sub_dir);
    g_free(sub_dir);
    gchar** parts = g_strsplit(raw, dir, -1);
    gchar* clip = g_strjoinv("<repo>", parts);
    g_strfreev(parts);
    g_free(dir);
    g_free(raw);
    gchar* s = g_strdup_printf("%s\nbutton %d clipboard [%s] tagbar %d minimap %d", dump,
                               w->click != NULL ? (gint)gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(w->click)) : -1,
                               clip,
                               preview_tagbar_shown(w->app),
                               w->app->viewer_minimap != NULL ? minimap_viewer_enabled(w->app) : -1);
    g_free(clip);
    g_free(dump);
    return s;
}

/* The right-click gesture attached to the label, or NULL */
static GtkGesture* gesture_of(GtkWidget* label) {
    GListModel* list = gtk_widget_observe_controllers(label);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c)) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The menu's clickable rows */
static void collect_buttons(GtkWidget* w, GPtrArray* out) {
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c)) g_ptr_array_add(out, c);
        else collect_buttons(c, out);
    }
}

static void set_text(World* w, gboolean headings) {
    GtkTextBuffer* b = w->app->buffer;
    gtk_text_buffer_set_text(b, "", -1);
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(b);
    if (gtk_text_tag_table_lookup(table, "md_h1") == NULL) gtk_text_buffer_create_tag(b, "md_h1", NULL);
    GtkTextIter end;
    for (gint i = 0; i < 6; i++) {
        gtk_text_buffer_get_end_iter(b, &end);
        if (headings && i % 2 == 0) gtk_text_buffer_insert_with_tags_by_name(b, &end, "Heading\n", -1, "md_h1", NULL);
        else gtk_text_buffer_insert(b, &end, "{ \"a\": 1, \"servers\": [] }\n", -1);
    }
}

static void run(guint rounds) {
    /* A file of a git work tree of the side's own (Copy Git Relative Path) */
    gchar* repo = g_strdup_printf("%s/repo-%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(repo, 0700);
    gchar* argv[] = { "git", "init", "-q", repo, NULL };
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    gchar* sub = g_build_filename(repo, "sub", NULL);
    g_mkdir_with_parents(sub, 0700);
    g_free(sub);
    repo_file = g_build_filename(repo, "sub", "data.json", NULL);
    g_file_set_contents(repo_file, "{}\n", -1, NULL);
    g_free(repo);
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        w.app->window = GTK_WINDOW(w.win);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 700, 400);
        w.app->notebook = gtk_notebook_new();
        w.app->text_view = gtk_text_view_new();
        w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.app->text_view));
        GtkWidget* sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w.app->text_view);
        GtkWidget* page = preview_tagbar_wrap(w.app, sw, w.app->text_view);
        gboolean labelled = gtk_side_pick(8) > 0;
        w.label = labelled ? gtk_label_new("Preview") : NULL;
        gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), page, w.label);
        if (!labelled) w.label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(w.app->notebook), page);
        gtk_window_set_child(GTK_WINDOW(w.win), w.app->notebook);
        if (gtk_side_pick(2)) minimap_viewer_new(w.app);
        gtk_window_present(GTK_WINDOW(w.win));
        set_text(&w, gtk_side_pick(2));
        CALL(preview_menu_attach)(w.app);
        w.click = w.label != NULL ? gesture_of(w.label) : NULL;
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 50);
        gint steps = 3 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(10);
            if (what == 0) {
                gint k = gtk_side_pick(4);
                const gchar* f = k == 0 ? NULL : k == 1 ? "/tmp/not-in-git.json" : repo_file;
                preview_state_set_file(w.app, f, f != NULL ? "name" : NULL);
                g_string_append_printf(s, "file %s", f != NULL ? (k == 1 ? f : "(repo)") : "(null)");
            } else if (what == 1) {
                gboolean headings = gtk_side_pick(2);
                set_text(&w, headings);
                g_string_append_printf(s, "text headings %d", headings);
            } else if (what == 2) {
                /* A value path at the cursor, or none */
                if (preview_state_path(w.app) == NULL) preview_state_set_file(w.app, repo_file, "data.json");
                PreviewDoc* doc = preview_doc_new();
                gboolean any = gtk_side_pick(3) > 0;
                if (any) preview_doc_add_path(doc, 0, GTK_SIDE_SOME(POINTS));
                preview_location_shown(w.app, doc, preview_state_path(w.app));
                preview_doc_free(doc);
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(w.app->buffer, &it, gtk_side_pick(20));
                gtk_text_buffer_place_cursor(w.app->buffer, &it);
                g_string_append_printf(s, "location %d", any);
            } else if (what == 3) {
                if (gtk_side_pick(2)) {
                    preview_tagbar_toggle(w.app);
                    g_string_append(s, "tagbar toggled");
                } else if (w.app->viewer_minimap != NULL) {
                    minimap_viewer_set_enabled(w.app, !minimap_viewer_enabled(w.app));
                    g_string_append(s, "minimap toggled");
                } else {
                    g_string_append(s, "nothing");
                }
            } else if (what < 7) {
                g_string_append(s, "right click");
                if (w.click != NULL) {
                    g_signal_emit_by_name(w.click, "pressed", 1, 5.0, 5.0);
                    GtkWidget* pop = popover_of(&w);
                    if (pop != NULL) gtk_side_watch_popover(pop);
                    if (pop != NULL && gtk_side_pick(2)) {
                        /* A row clicked at once */
                        gtk_side_settle(w.win);
                        GPtrArray* buttons = g_ptr_array_new();
                        collect_buttons(pop, buttons);
                        guint k = gtk_side_pick(buttons->len);
                        g_string_append_printf(s, ", row %u of %u clicked", k, buttons->len);
                        g_signal_emit_by_name(buttons->pdata[k], "clicked");
                        g_ptr_array_free(buttons, TRUE);
                    }
                }
            } else if (what < 9) {
                GtkWidget* pop = popover_of(&w);
                GPtrArray* buttons = g_ptr_array_new();
                if (pop != NULL) collect_buttons(pop, buttons);
                if (buttons->len > 0) {
                    guint k = gtk_side_pick(buttons->len);
                    g_string_append_printf(s, "click row %u of %u", k, buttons->len);
                    g_signal_emit_by_name(buttons->pdata[k], "clicked");
                } else {
                    g_string_append(s, "click: no menu");
                }
                g_ptr_array_free(buttons, TRUE);
            } else {
                GtkWidget* pop = popover_of(&w);
                g_string_append_printf(s, "close %d", pop != NULL);
                if (pop != NULL) gtk_popover_popdown(GTK_POPOVER(pop));
            }
            gtk_side_settle(w.win);
            gchar* st = state(&w);
            g_string_append_printf(s, "\n%s", st);
            g_free(st);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 10);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_menu", run);
}
