/* Differential test of video_tab (tools/rust_difftest.sh
 * src/media/video_tab.c), on the frame of gtk_side.h, with GStreamer
 * (silent: tests/media_test_files.h). The editor panel (editor_notebooks,
 * editor_detach_tabs / editor_attach_tabs), the players, the track menu
 * and the preview's player are the real ones, the same on both sides.
 *
 * The parent makes the files once: a movie with two audio tracks and
 * subtitles, a clip with no sound, a text named .mkv, a missing file and a
 * text file. Each round: an AppData with two workspaces, a window made by
 * hand: the explorer, the preview box (the preview notebook: the preview's
 * stack, its player set up) and the editor panel in a paned, an entry.
 * Random steps: a video opened (video_tab_open, its name or another; the
 * preview's player playing first; another one opened at once, before the
 * first is ready), a tab of a path in a notebook (video_tab_open_in: the
 * preview's, an editor notebook, one of a hidden panel, NULL; a text file),
 * Ctrl+W (video_tab_close_shown), the focus given to a tab or the entry, a
 * key to a tab (the seeks more often, the play keys, the track keys,
 * others; with modifiers), a middle click on a tab's label, the other
 * workspace shown (as workspace.c: the tabs hidden, the editor panel
 * detached, the other one attached, its tabs shown; a tab played first), a
 * workspace removed (the shown one or the other, its editor panel then
 * dropped), the preview notebook's page changed, a page taken out of it,
 * the preview box hidden (a video put in it) or shown (its last page in
 * front; then the focus to the entry and Ctrl+W), the preview's player
 * playing, a tab played to its end (then Space), the API on NULL. Compared
 * after each step, once GStreamer is done (prepared or error, no seek, a
 * play in its last 600 ms ended) and then once every player is paused and
 * the state still for 300 ms: every page of the notebooks (a tab's label,
 * its bar, its root and controllers, the stream: file, prepared, audio /
 * video, playing, ended, error; the timestamp after a seek taken from a
 * pause), the hidden panels' notebooks, the tabs kept by the hidden
 * workspaces, the number of app->video_pages, the current pages, the focus,
 * the preview's stream playing; the streams of the tabs gone (file let go,
 * playing); the app events; every message logged (GTK's rendering debug
 * left out).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/video_tab.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "media/video.h"
#include "preview/preview_state.h"
#include "../../tests/media_test_files.h"
#include "gtk_side.h"

void c_video_tab_open(AppData* app, const gchar* name, const gchar* path);
GtkWidget* c_video_tab_open_in(AppData* app, const gchar* path, GtkNotebook* nb);
gboolean c_video_tab_close_shown(AppData* app);
void c_video_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_video_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_video_tab_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define TAB_KEY "lookin-video-tab"

static const gchar* const FILES[] = {"movie.mkv", "clip.mkv", "notes.mkv", "missing.mkv", "a.txt"};
static const gchar* const OTHER_NAMES[] = {"Renamed.AVI", "a very long name of a video file.mkv", "été.webm"};

typedef struct {
    GtkWidget* win;
    GtkWidget* entry;
    GtkWidget* stack;
    AppData* app;
} World;

static World* W;
static GString* events;

static gchar* path_of(gint i) {
    return g_build_filename(g_getenv("MEDIA_DIR"), FILES[i], NULL);
}

/* The notebooks in w (depth first) */
static void notebooks_in(GtkWidget* w, GPtrArray* out) {
    if (w == NULL) return;
    if (GTK_IS_NOTEBOOK(w)) {
        g_ptr_array_add(out, w);
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        notebooks_in(c, out);
    }
}

/* Every notebook: the preview's, the editor panel's, the hidden panels' */
static GPtrArray* all_notebooks(World* w) {
    GPtrArray* out = g_ptr_array_new();
    g_ptr_array_add(out, w->app->notebook);
    notebooks_in(w->app->editor_box, out);
    for (gint ws = 0; ws < 2; ws++) notebooks_in(w->app->workspaces[ws].editor_panel, out);
    return out;
}

static gchar* nb_name(GtkNotebook* nb) {
    if (nb == NULL) return g_strdup("NULL");
    if (GTK_WIDGET(nb) == W->app->notebook) return g_strdup("preview");
    GPtrArray* nbs = g_ptr_array_new();
    notebooks_in(W->app->editor_box, nbs);
    guint i;
    gchar* name = NULL;
    if (g_ptr_array_find(nbs, nb, &i)) name = g_strdup_printf("editor%u", i);
    for (gint ws = 0; ws < 2 && name == NULL; ws++) {
        g_ptr_array_set_size(nbs, 0);
        notebooks_in(W->app->workspaces[ws].editor_panel, nbs);
        if (g_ptr_array_find(nbs, nb, &i)) name = g_strdup_printf("hidden%d.%u", ws, i);
    }
    g_ptr_array_unref(nbs);
    return name != NULL ? name : g_strdup("other");
}

static GtkNotebook* notebook_of(GtkWidget* page) {
    GtkWidget* p = gtk_widget_get_parent(page);
    GtkWidget* nb = p != NULL ? gtk_widget_get_ancestor(p, GTK_TYPE_NOTEBOOK) : NULL;
    return nb != NULL && gtk_notebook_page_num(GTK_NOTEBOOK(nb), page) >= 0 ? GTK_NOTEBOOK(nb) : NULL;
}

static void on_layout(AppData* app) {
    (void)app;
    g_string_append(events, "[layout]");
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(events, "[chrome]");
}

static void on_rebuilt(AppData* app) {
    (void)app;
    g_string_append(events, "[rebuilt]");
}

static gboolean is_tab(GtkWidget* page) {
    return page != NULL && g_object_get_data(G_OBJECT(page), TAB_KEY) != NULL;
}

static GtkMediaStream* tab_stream(GtkWidget* root) {
    GtkWidget* video = gtk_widget_get_first_child(root);
    return video != NULL && GTK_IS_VIDEO(video) ? gtk_video_get_media_stream(GTK_VIDEO(video)) : NULL;
}

/* Every tab's root: in the notebooks, then kept by the workspaces */
static GPtrArray* all_tabs(World* w) {
    GPtrArray* out = g_ptr_array_new();
    GPtrArray* nbs = all_notebooks(w);
    for (guint k = 0; k < nbs->len; k++) {
        GtkNotebook* nb = g_ptr_array_index(nbs, k);
        for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
            GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
            if (is_tab(p)) g_ptr_array_add(out, p);
        }
    }
    g_ptr_array_unref(nbs);
    for (gint ws = 0; ws < 2; ws++) {
        GPtrArray* kept = w->app->workspaces[ws].video_pages;
        for (guint i = 0; kept != NULL && i < kept->len; i++) g_ptr_array_add(out, g_ptr_array_index(kept, i));
    }
    return out;
}

static void dump_controllers(GString* s, GtkWidget* wdg) {
    GListModel* list = gtk_widget_observe_controllers(wdg);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        g_string_append_printf(s, " ctrl %s phase %d", G_OBJECT_TYPE_NAME(c),
                               gtk_event_controller_get_propagation_phase(c));
        if (GTK_IS_GESTURE_SINGLE(c)) {
            g_string_append_printf(s, " button %u", gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)));
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_string_append_c(s, '\n');
}

static void dump_tab(GString* s, GtkWidget* root, GtkWidget* label) {
    gchar* one = widget_dump_one(root);
    g_string_append_printf(s, "  root %s", one);
    g_free(one);
    dump_controllers(s, root);
    GtkWidget* video = gtk_widget_get_first_child(root);
    if (video != NULL && GTK_IS_VIDEO(video)) {
        g_string_append_printf(s, "  video autoplay %d loop %d focusable %d expand %d,%d\n",
                               gtk_video_get_autoplay(GTK_VIDEO(video)), gtk_video_get_loop(GTK_VIDEO(video)),
                               gtk_widget_get_focusable(video), gtk_widget_get_hexpand(video),
                               gtk_widget_get_vexpand(video));
        GtkWidget* bar = gtk_widget_get_next_sibling(video);
        if (bar != NULL) {
            gchar* d = widget_dump(bar);
            g_string_append(s, d);
            g_free(d);
        }
    }
    if (label != NULL) {
        gchar* d = widget_dump(label);
        g_string_append(s, d);
        g_free(d);
        g_string_append(s, "  label");
        dump_controllers(s, label);
    }
    GtkMediaStream* st = tab_stream(root);
    if (st != NULL) {
        GFile* f = gtk_media_file_get_file(GTK_MEDIA_FILE(st));
        gchar* base = f != NULL ? g_file_get_basename(f) : NULL;
        const GError* err = gtk_media_stream_get_error(st);
        g_string_append_printf(s, "  stream %s file %s prepared %d audio %d video %d playing %d ended %d error %s",
                               G_OBJECT_TYPE_NAME(st), base ? base : "-", gtk_media_stream_is_prepared(st),
                               gtk_media_stream_has_audio(st), gtk_media_stream_has_video(st),
                               gtk_media_stream_get_playing(st), gtk_media_stream_get_ended(st),
                               err != NULL ? err->message : "-");
        if (g_object_get_data(G_OBJECT(st), "ts-known") != NULL && !gtk_media_stream_get_playing(st)) {
            g_string_append_printf(s, " timestamp %" G_GINT64_FORMAT, gtk_media_stream_get_timestamp(st));
        }
        g_string_append_c(s, '\n');
        g_free(base);
    }
}

/* The first GtkVideo in wdg, or NULL */
static GtkWidget* find_video(GtkWidget* wdg) {
    if (wdg == NULL || GTK_IS_VIDEO(wdg)) return wdg;
    for (GtkWidget* c = gtk_widget_get_first_child(wdg); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_video(c);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The stream of the preview's player, or NULL */
static GtkMediaStream* preview_stream(World* w) {
    GtkWidget* v = find_video(gtk_stack_get_child_by_name(GTK_STACK(w->stack), "video"));
    return v != NULL ? gtk_video_get_media_stream(GTK_VIDEO(v)) : NULL;
}

static gchar* state_text(World* w) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "ws %d video_pages %u\n", w->app->current_ws,
                           w->app->video_pages != NULL ? w->app->video_pages->len : 0);
    GPtrArray* nbs = all_notebooks(w);
    for (guint k = 0; k < nbs->len; k++) {
        GtkNotebook* nb = g_ptr_array_index(nbs, k);
        gchar* name = nb_name(nb);
        g_string_append_printf(s, "notebook %s current %d in window %d\n", name, gtk_notebook_get_current_page(nb),
                               gtk_widget_get_root(GTK_WIDGET(nb)) == GTK_ROOT(w->win));
        g_free(name);
        for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
            GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
            if (!is_tab(p)) {
                g_string_append_printf(s, " page %d other\n", i);
                continue;
            }
            g_string_append_printf(s, " page %d tab mapped %d reorder %d detach %d\n", i, gtk_widget_get_mapped(p),
                                   gtk_notebook_get_tab_reorderable(nb, p), gtk_notebook_get_tab_detachable(nb, p));
            dump_tab(s, p, gtk_notebook_get_tab_label(nb, p));
        }
    }
    g_ptr_array_unref(nbs);
    for (gint ws = 0; ws < 2; ws++) {
        g_string_append_printf(s, "panel of ws %d: %d\n", ws, w->app->workspaces[ws].editor_panel != NULL);
    }
    for (gint ws = 0; ws < 2; ws++) {
        GPtrArray* kept = w->app->workspaces[ws].video_pages;
        g_string_append_printf(s, "kept by ws %d: %d\n", ws, kept != NULL ? (gint)kept->len : -1);
        for (guint i = 0; kept != NULL && i < kept->len; i++) {
            GtkWidget* root = g_ptr_array_index(kept, i);
            g_string_append_printf(s, " kept %u parent %d tab %d\n", i, gtk_widget_get_parent(root) != NULL,
                                   is_tab(root));
            dump_tab(s, root, NULL);
        }
    }
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(w->win));
    const gchar* where = f == NULL ? "none" : f == w->entry ? "entry" : "other";
    gint which = -1;
    GPtrArray* tabs = all_tabs(w);
    for (guint i = 0; f != NULL && i < tabs->len; i++) {
        GtkWidget* root = g_ptr_array_index(tabs, i);
        if (f == root || gtk_widget_is_ancestor(f, root)) {
            which = (gint)i;
            where = GTK_IS_VIDEO(f) ? "tab video" : "tab";
        }
    }
    g_ptr_array_unref(tabs);
    g_string_append_printf(s, "focus %s %d\n", where, which);
    GtkMediaStream* pv = preview_stream(w);
    g_string_append_printf(s, "preview stream %d playing %d\n", pv != NULL, pv != NULL && gtk_media_stream_get_playing(pv));
    return g_string_free(s, FALSE);
}

/* GTK's rendering debug, as many as frames drawn: left out */
static void quiet_log(void) {
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
}

static void spin_ms(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Not prepared yet (nor in error), seeking, or playing its last 600 ms
 * (about to end: ended once it has) */
static gboolean busy(GtkMediaStream* st) {
    if (st == NULL || gtk_media_file_get_file(GTK_MEDIA_FILE(st)) == NULL) return FALSE;
    if ((!gtk_media_stream_is_prepared(st) && gtk_media_stream_get_error(st) == NULL) ||
        gtk_media_stream_is_seeking(st)) {
        return TRUE;
    }
    gint64 duration = gtk_media_stream_get_duration(st);
    return gtk_media_stream_get_playing(st) && duration > 0 &&
           duration - gtk_media_stream_get_timestamp(st) < 600000;
}

/* GStreamer done (prepared or error, no seek, not about to end) for every
 * tab, at most 8 s */
static void wait_streams(World* w) {
    gint64 cap = g_get_monotonic_time() + 8 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < cap) {
        gboolean any = FALSE;
        GPtrArray* tabs = all_tabs(w);
        for (guint i = 0; i < tabs->len && !any; i++) any = busy(tab_stream(g_ptr_array_index(tabs, i)));
        g_ptr_array_unref(tabs);
        if (!any) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    spin_ms(20);
}

/* The state now (playing or not), then every player paused (the timestamp
 * unknown after a play) and the state still for 300 ms (at most 6 s) */
static void settle(World* w, GString* s) {
    wait_streams(w);
    gchar* now = state_text(w);
    g_string_append_printf(s, "%s-- paused:\n", now);
    g_free(now);
    GPtrArray* tabs = all_tabs(w);
    for (guint i = 0; i < tabs->len; i++) {
        GtkMediaStream* st = tab_stream(g_ptr_array_index(tabs, i));
        if (st != NULL && gtk_media_stream_get_playing(st)) {
            gtk_media_stream_pause(st);
            g_object_set_data(G_OBJECT(st), "ts-known", NULL);
        }
    }
    g_ptr_array_unref(tabs);
    if (W->app->video != NULL) video_preview_pause(W->app);
    gint64 cap = g_get_monotonic_time() + 6 * G_USEC_PER_SEC;
    gchar* last = state_text(w);
    gint64 since = g_get_monotonic_time();
    while (g_get_monotonic_time() < cap) {
        spin_ms(20);
        now = state_text(w);
        if (strcmp(now, last) != 0) {
            g_free(last);
            last = now;
            since = g_get_monotonic_time();
        } else {
            g_free(now);
            if (g_get_monotonic_time() - since >= 300000) break;
        }
    }
    g_string_append(s, last);
    g_free(last);
}

static GtkWidget* pick_tab(World* w) {
    GPtrArray* tabs = all_tabs(w);
    GtkWidget* t = tabs->len > 0 ? g_ptr_array_index(tabs, gtk_side_pick((gint)tabs->len)) : NULL;
    g_ptr_array_unref(tabs);
    return t;
}

/* The streams of every tab (owned refs) */
static GPtrArray* tab_streams(World* w) {
    GPtrArray* out = g_ptr_array_new_with_free_func(g_object_unref);
    GPtrArray* tabs = all_tabs(w);
    for (guint i = 0; i < tabs->len; i++) {
        GtkMediaStream* st = tab_stream(g_ptr_array_index(tabs, i));
        if (st != NULL) g_ptr_array_add(out, g_object_ref(st));
    }
    g_ptr_array_unref(tabs);
    return out;
}

static GtkEventController* controller(GtkWidget* wdg, GType type, guint button) {
    GtkEventController* found = NULL;
    GListModel* list = gtk_widget_observe_controllers(wdg);
    for (guint i = 0; i < g_list_model_get_n_items(list) && found == NULL; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) &&
            (button == 0 || gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)) {
            found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static void switch_ws(World* w, GString* s) {
    gint cur = w->app->current_ws;
    g_string_append_printf(s, " ws %d -> %d", cur, 1 - cur);
    CALL(video_tab_workspace_hidden)(w->app, &w->app->workspaces[cur]);
    w->app->workspaces[cur].editor_panel = editor_detach_tabs(w->app);
    w->app->current_ws = 1 - cur;
    GtkWidget* panel = w->app->workspaces[1 - cur].editor_panel;
    w->app->workspaces[1 - cur].editor_panel = NULL;
    editor_attach_tabs(w->app, NULL, panel);
    CALL(video_tab_workspace_shown)(w->app, &w->app->workspaces[1 - cur]);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        W = &w;
        w.app = g_new0(AppData, 1);
        w.app->num_workspaces = 2;
        w.app->current_ws = 0;
        AppData* app = w.app;
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
        w.win = gtk_window_new();
        GtkWidget* root = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_widget_set_size_request(root, 1000, 400);
        app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        app->tree_view = gtk_button_new_with_label("tree");
        gtk_box_append(GTK_BOX(app->left_vbox), app->tree_view);
        gtk_box_append(GTK_BOX(root), app->left_vbox);
        app->editor_paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
        gtk_widget_set_hexpand(app->editor_paned, TRUE);
        gtk_box_append(GTK_BOX(root), app->editor_paned);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        app->notebook = gtk_notebook_new();
        gtk_notebook_set_scrollable(GTK_NOTEBOOK(app->notebook), TRUE);
        gtk_widget_set_vexpand(app->notebook, TRUE);
        w.stack = gtk_stack_new();
        GtkWidget* view = gtk_text_view_new();
        gtk_stack_add_named(GTK_STACK(w.stack), view, "text");
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), w.stack, gtk_label_new("Preview"));
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->editor_box, TRUE);
        gtk_paned_set_start_child(GTK_PANED(app->editor_paned), app->viewer_box);
        gtk_paned_set_end_child(GTK_PANED(app->editor_paned), app->editor_box);
        gtk_paned_set_shrink_start_child(GTK_PANED(app->editor_paned), FALSE);
        gtk_paned_set_shrink_end_child(GTK_PANED(app->editor_paned), FALSE);
        gtk_paned_set_position(GTK_PANED(app->editor_paned), 450);
        w.entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(root), w.entry);
        gtk_window_set_child(GTK_WINDOW(w.win), root);
        app->window = GTK_WINDOW(w.win);
        app->preview_stack = w.stack;
        app->text_view = view;
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
        video_preview_init(w.app);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 50);
        g_string_truncate(events, 0);
        GString* s = g_string_new("init\n");
        gchar* st = state_text(&w);
        g_string_append(s, st);
        g_free(st);
        gchar* label = g_strdup_printf("round %u init", round);
        quiet_log();
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = i == 0 && gtk_side_pick(4) != 0 ? 0 : gtk_side_pick(21);
            g_string_truncate(s, 0);
            g_string_truncate(events, 0);
            g_string_append_printf(s, "step %d:", what);
            GPtrArray* before = tab_streams(&w);
            switch (what) {
            case 0:
            case 1:
            case 2: { /* a video opened */
                gint f = gtk_side_pick(4);
                gchar* full = path_of(f);
                const gchar* name = gtk_side_pick(4) == 0 ? GTK_SIDE_SOME(OTHER_NAMES) : FILES[f];
                g_string_append_printf(s, " open %s as %s", FILES[f], name);
                /* The preview's player playing first (paused by the tab) */
                GtkMediaStream* pv = preview_stream(&w);
                if (gtk_side_pick(3) == 0 && pv != NULL && gtk_media_stream_is_prepared(pv)) {
                    g_string_append(s, " (preview playing)");
                    gtk_media_stream_play(pv);
                }
                CALL(video_tab_open)(w.app, name, full);
                g_free(full);
                /* Another one at once: the first tab out of sight before
                 * it is ready (not played) */
                if (gtk_side_pick(3) == 0) {
                    gint f2 = gtk_side_pick(4);
                    full = path_of(f2);
                    g_string_append_printf(s, " then %s", FILES[f2]);
                    CALL(video_tab_open)(w.app, FILES[f2], full);
                    g_free(full);
                }
                break;
            }
            case 3:
            case 4:
            case 5: { /* a tab in a notebook */
                gint f = gtk_side_pick(G_N_ELEMENTS(FILES));
                gchar* full = path_of(f);
                GPtrArray* nbs = all_notebooks(&w);
                gint how = gtk_side_pick(5);
                GtkNotebook* nb = how == 0   ? NULL
                                  : how <= 2 ? GTK_NOTEBOOK(w.app->notebook)
                                             : g_ptr_array_index(nbs, gtk_side_pick((gint)nbs->len));
                g_ptr_array_unref(nbs);
                GtkWidget* got = CALL(video_tab_open_in)(w.app, full, nb);
                gchar* asked = nb_name(nb);
                gchar* where = got == NULL ? g_strdup("NULL") : nb_name(notebook_of(got));
                g_string_append_printf(s, " open in %s %s -> %s", asked, FILES[f], where);
                g_free(asked);
                g_free(where);
                g_free(full);
                break;
            }
            case 6: /* Ctrl+W */
                g_string_append_printf(s, " close shown -> %d", CALL(video_tab_close_shown)(w.app));
                break;
            case 7: { /* the focus */
                GtkWidget* t = gtk_side_pick(3) == 0 ? NULL : pick_tab(&w);
                if (t != NULL) {
                    GtkWidget* video = gtk_widget_get_first_child(t);
                    g_string_append_printf(s, " focus tab -> %d", gtk_widget_grab_focus(video));
                } else {
                    g_string_append(s, " focus entry");
                    gtk_widget_grab_focus(w.entry);
                }
                break;
            }
            case 8:
            case 9:
            case 10: { /* a key */
                static const guint KEYS[] = {GDK_KEY_space, GDK_KEY_k, GDK_KEY_Left, GDK_KEY_Right,
                                             GDK_KEY_Home, GDK_KEY_a, GDK_KEY_s, GDK_KEY_x, GDK_KEY_Up};
                static const GdkModifierType MODS[] = {GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SHIFT_MASK,
                                                       GDK_SUPER_MASK, GDK_BUTTON1_MASK, GDK_LOCK_MASK};
                GtkWidget* t = pick_tab(&w);
                if (t == NULL) break;
                GtkMediaStream* stream = tab_stream(t);
                guint key = gtk_side_pick(2) == 0 ? KEYS[2 + gtk_side_pick(3)] : KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = gtk_side_pick(4) == 0 ? MODS[gtk_side_pick(G_N_ELEMENTS(MODS))] : 0;
                gboolean tracks = key == GDK_KEY_a || key == GDK_KEY_s;
                /* An audio track changed while paused, or the subtitles
                 * twice, may never come back (GStreamer, both sides): it
                 * plays first (the subtitles changed once while paused) */
                gboolean paused_sub = key == GDK_KEY_s && stream != NULL &&
                                      g_object_get_data(G_OBJECT(stream), "paused-sub") == NULL &&
                                      gtk_side_pick(2) == 0;
                if (paused_sub) g_object_set_data(G_OBJECT(stream), "paused-sub", GINT_TO_POINTER(1));
                if (tracks && !paused_sub && stream != NULL && gtk_media_stream_is_prepared(stream)) {
                    gtk_media_stream_play(stream);
                    spin_ms(100);
                }
                gboolean paused = stream != NULL && !gtk_media_stream_get_playing(stream);
                gboolean ret = FALSE;
                GtkEventController* keys = controller(t, GTK_TYPE_EVENT_CONTROLLER_KEY, 0);
                if (keys != NULL) g_signal_emit_by_name(keys, "key-pressed", key, 0u, mods, &ret);
                g_string_append_printf(s, " key %x mods %x -> %d", key, mods, ret);
                if (tracks) spin_ms(800);
                /* A seek taken from a pause: the files last 4 s at most,
                 * the place is known (Home: the start, Left from there:
                 * the start, Right: the end) */
                if (stream != NULL && paused && ret && gtk_media_stream_is_seekable(stream) &&
                    (key == GDK_KEY_Home || key == GDK_KEY_Left || key == GDK_KEY_Right) &&
                    (g_object_get_data(G_OBJECT(stream), "ts-known") != NULL || key != GDK_KEY_Left)) {
                    g_object_set_data(G_OBJECT(stream), "ts-known", GINT_TO_POINTER(1));
                }
                break;
            }
            case 11: { /* a middle click on a label */
                GtkWidget* t = pick_tab(&w);
                GtkNotebook* nb = t != NULL ? notebook_of(t) : NULL;
                GtkWidget* l = nb != NULL ? gtk_notebook_get_tab_label(nb, t) : NULL;
                GtkEventController* click = l != NULL ? controller(l, GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_MIDDLE) : NULL;
                g_string_append_printf(s, " middle click %d", click != NULL);
                if (click != NULL) g_signal_emit_by_name(click, "released", 1, 4.0, 4.0);
                break;
            }
            case 12:
            case 13: { /* the other workspace, a tab played first */
                GtkWidget* t = gtk_side_pick(2) == 0 ? pick_tab(&w) : NULL;
                GtkMediaStream* stream = t != NULL ? tab_stream(t) : NULL;
                if (stream != NULL && gtk_media_stream_is_prepared(stream)) {
                    g_string_append(s, " played");
                    gtk_media_stream_play(stream);
                    g_object_set_data(G_OBJECT(stream), "ts-known", NULL);
                }
                switch_ws(&w, s);
                break;
            }
            case 14:
            case 19: { /* a workspace removed */
                gint which = gtk_side_pick(3) != 0 ? w.app->current_ws : 1 - w.app->current_ws;
                g_string_append_printf(s, " remove ws %d", which);
                CALL(video_tab_workspace_removed)(w.app, &w.app->workspaces[which]);
                CALL(video_tab_workspace_removed)(w.app, &w.app->workspaces[which]);
                /* Its editor panel dropped (the shown one detached first) */
                if (which == w.app->current_ws) {
                    GtkWidget* panel = editor_detach_tabs(w.app);
                    if (panel != NULL) g_object_unref(panel);
                    editor_attach_tabs(w.app, NULL, NULL);
                } else {
                    g_clear_object(&w.app->workspaces[which].editor_panel);
                }
                break;
            }
            case 15: { /* the preview notebook's page; a page taken out;
                        * the preview box hidden or shown */
                GtkNotebook* nb = GTK_NOTEBOOK(w.app->notebook);
                gint how = gtk_side_pick(3);
                if (how == 2) {
                    gboolean vis = !gtk_widget_get_visible(w.app->viewer_box);
                    g_string_append_printf(s, " preview box shown %d", vis);
                    /* (a tab of a video put there, the last page shown, the
                     * focus out of the tabs) */
                    if (!vis) {
                        gint f = gtk_side_pick(4);
                        gchar* full = path_of(f);
                        g_string_append_printf(s, " (%s in it: %d)", FILES[f],
                                               CALL(video_tab_open_in)(w.app, full, nb) != NULL);
                        g_free(full);
                    }
                    gtk_notebook_set_current_page(nb, gtk_notebook_get_n_pages(nb) - 1);
                    gtk_widget_set_visible(w.app->viewer_box, vis);
                    if (gtk_side_pick(2) == 0) {
                        gtk_widget_grab_focus(w.entry);
                        g_string_append_printf(s, " close shown -> %d", CALL(video_tab_close_shown)(w.app));
                    }
                } else if (how == 0) {
                    gint n = gtk_side_pick(gtk_notebook_get_n_pages(nb));
                    g_string_append_printf(s, " preview page %d", n);
                    gtk_notebook_set_current_page(nb, n);
                } else {
                    /* (out of the preview notebook only: an editor notebook
                     * left empty is the editor's to clean up) */
                    gint n = gtk_notebook_get_n_pages(nb);
                    gint p = n > 1 ? 1 + gtk_side_pick(n - 1) : -1;
                    g_string_append_printf(s, " page %d taken out", p);
                    if (p > 0) gtk_notebook_remove_page(nb, p);
                }
                break;
            }
            case 16: { /* the preview's player playing */
                gchar* full = path_of(1);
                g_string_append(s, " preview play");
                render_video_preview(w.app, "clip.mkv", full);
                g_free(full);
                gtk_notebook_set_current_page(GTK_NOTEBOOK(w.app->notebook), 0);
                /* From the start (it lasts 3 s): playing when recorded */
                GtkMediaStream* pv = preview_stream(&w);
                gint64 cap = g_get_monotonic_time() + 6 * G_USEC_PER_SEC;
                while (pv != NULL && !gtk_media_stream_is_prepared(pv) && g_get_monotonic_time() < cap) {
                    if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
                }
                if (pv != NULL && gtk_media_stream_is_seekable(pv)) {
                    gtk_media_stream_seek(pv, 0);
                    while (gtk_media_stream_is_seeking(pv) && g_get_monotonic_time() < cap) {
                        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
                    }
                }
                while (g_get_monotonic_time() < cap) {
                    gchar* t = state_text(&w);
                    gboolean on = strstr(t, "preview stream 1 playing 1") != NULL;
                    g_free(t);
                    if (on) break;
                    video_preview_toggle_play(w.app);
                    spin_ms(100);
                }
                break;
            }
            case 17:
            case 18: { /* a tab played to the end */
                GtkWidget* t = pick_tab(&w);
                GtkMediaStream* stream = t != NULL ? tab_stream(t) : NULL;
                if (stream == NULL || !gtk_media_stream_is_prepared(stream) || !gtk_media_stream_is_seekable(stream)) {
                    break;
                }
                g_string_append(s, " to the end");
                gtk_media_stream_seek(stream, gtk_media_stream_get_duration(stream) - 300000);
                gtk_media_stream_play(stream);
                g_object_set_data(G_OBJECT(stream), "ts-known", NULL);
                gint64 cap = g_get_monotonic_time() + 4 * G_USEC_PER_SEC;
                while (!gtk_media_stream_get_ended(stream) && g_get_monotonic_time() < cap) {
                    if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
                }
                g_string_append_printf(s, " ended %d", gtk_media_stream_get_ended(stream));
                if (gtk_side_pick(2) == 0) { /* Space: from the start */
                    gboolean ret = FALSE;
                    GtkEventController* keys = controller(t, GTK_TYPE_EVENT_CONTROLLER_KEY, 0);
                    if (keys != NULL) g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_space, 0u, 0, &ret);
                    g_string_append_printf(s, " space -> %d", ret);
                }
                break;
            }
            default: /* NULL */
                g_string_append(s, " null");
                CALL(video_tab_open)(NULL, "a.mkv", "/a.mkv");
                CALL(video_tab_open)(w.app, NULL, "/a.mkv");
                CALL(video_tab_open)(w.app, "a.mkv", NULL);
                g_string_append_printf(s, " %d", CALL(video_tab_open_in)(NULL, "/a.mkv", GTK_NOTEBOOK(w.app->notebook)) != NULL);
                g_string_append_printf(s, " %d", CALL(video_tab_open_in)(w.app, NULL, GTK_NOTEBOOK(w.app->notebook)) != NULL);
                g_string_append_printf(s, " %d", CALL(video_tab_close_shown)(NULL));
                CALL(video_tab_workspace_hidden)(NULL, &w.app->workspaces[0]);
                CALL(video_tab_workspace_hidden)(w.app, NULL);
                CALL(video_tab_workspace_shown)(NULL, &w.app->workspaces[0]);
                CALL(video_tab_workspace_shown)(w.app, NULL);
                CALL(video_tab_workspace_removed)(NULL, &w.app->workspaces[0]);
                CALL(video_tab_workspace_removed)(w.app, NULL);
                AppData* bare = g_new0(AppData, 1);
                CALL(video_tab_open)(bare, "a.mkv", "/a.mkv");
                CALL(video_tab_workspace_hidden)(bare, &bare->workspaces[0]);
                CALL(video_tab_workspace_shown)(bare, &bare->workspaces[0]);
                g_string_append_printf(s, " bare %d %d", CALL(video_tab_close_shown)(bare), bare->video_pages != NULL);
                g_free(bare);
                break;
            }
            g_string_append_c(s, '\n');
            settle(&w, s);
            /* The streams of the tabs gone: stopped, their file let go */
            GPtrArray* after = tab_streams(&w);
            for (guint k = 0; k < before->len; k++) {
                GtkMediaStream* st = g_ptr_array_index(before, k);
                if (g_ptr_array_find(after, st, NULL)) continue;
                GFile* f = gtk_media_file_get_file(GTK_MEDIA_FILE(st));
                g_string_append_printf(s, "gone: stream file %d playing %d\n", f != NULL,
                                       gtk_media_stream_get_playing(st));
            }
            g_ptr_array_unref(after);
            g_ptr_array_unref(before);
            g_string_append_printf(s, "events %s\n", events->str);
            label = g_strdup_printf("round %u step %d", round, i);
            quiet_log();
            gtk_side_record(label, s->str);
            g_free(label);
        }
        /* The tabs go with their notebooks and the workspaces */
        for (gint ws = 0; ws < 2; ws++) {
            g_clear_pointer(&w.app->workspaces[ws].video_pages, g_ptr_array_unref);
            g_clear_object(&w.app->workspaces[ws].editor_panel);
        }
        video_preview_free(w.app);
        spin_ms(50);
        g_clear_object(&w.app->preview_cancellable);
        preview_state_free(w.app);
        gtk_window_destroy(GTK_WINDOW(w.win));
        spin_ms(20);
        g_clear_pointer(&w.app->video_pages, g_ptr_array_unref);
        /* w.app leaks: an idle of the editor panel may still hold it */
        g_string_free(s, TRUE);
    }
}

/* The media files, made once for both sides */
static gchar* make_media(void) {
    gchar* dir = g_dir_make_tmp("diff-video-tab-XXXXXX", NULL);
    gchar* registry = g_build_filename(dir, "registry.bin", NULL);
    g_setenv("GST_REGISTRY", registry, TRUE);
    g_free(registry);
    if (!media_test_init()) {
        g_printerr("GStreamer cannot make the media files (plugins missing)\n");
        exit(2);
    }
    static const MediaTestKind KINDS[] = {MEDIA_TEST_MOVIE, MEDIA_TEST_CLIP};
    for (guint k = 0; k < G_N_ELEMENTS(KINDS); k++) {
        gchar* path = media_test_make(dir, KINDS[k]);
        if (path == NULL) {
            g_printerr("media file %u not made\n", k);
            exit(2);
        }
        g_free(path);
    }
    gchar* p = g_build_filename(dir, "notes.mkv", NULL);
    g_file_set_contents(p, "These are notes, not a video.\n", -1, NULL);
    g_free(p);
    p = g_build_filename(dir, "a.txt", NULL);
    g_file_set_contents(p, "text\n", -1, NULL);
    g_free(p);
    return dir;
}

int main(int argc, char** argv) {
    gchar* dir = NULL;
    /* A side run alone (DIFF_SIDE) makes them too, without removing them */
    if (g_getenv("MEDIA_DIR") == NULL && argc >= 3 && atoi(argv[1]) > 0) {
        dir = make_media();
        g_setenv("MEDIA_DIR", dir, TRUE);
    } else {
        media_test_init(); /* the environment of a silent GStreamer */
    }
    int rc = gtk_side_main(argc, argv, "video_tab", run);
    if (dir != NULL) gtk_side_remove_tree(dir);
    return rc;
}
