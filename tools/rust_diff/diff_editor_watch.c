/* Differential test of editor_watch (tools/rust_difftest.sh
 * src/editor/editor_watch.c), on the frame of gtk_side.h.
 *
 * Each side works in its own folder (dir0, dir1; masked in the records) with
 * three files. Each round: an application window (a dialog overlay) and one
 * to three editor tabs on those files, two of them at times views of one
 * buffer (a split, one passive), in Notepad, Vim, Emacs or Org-mode, a
 * container box holding the scrolled view; the mode hooks set (fakes: auto
 * reload yes or no, messages recorded) or not. Random steps: the file on
 * disk rewritten (other text, the same text, Latin-1, CRLF, binary, larger
 * than 2 MiB), replaced through a rename (new inode), removed, recreated,
 * moved away and back (the same stamp); the buffer edited (modified);
 * editor_watch_record(), _retarget() to another file, _disk_changed(),
 * _is_reloading(), _reload_tab() (NULL app, NULL tab, no error out),
 * _check_tab() (twice, the second forced or not), _check_all(),
 * _before_save() and _reload_interactive() with the dialog answered (each
 * button, Escape), _sync_view(), a click on a banner button (Compare,
 * Reload, Keep), the main loop run until the monitors' debounced check is
 * done. diff_tab_open_texts() is a fake recording (wrapped, still C).
 * editor_watch_free() at the end of the round, then every file changed
 * (nothing may happen then). Compared after each step: return values and
 * errors, every buffer's text, modified flag and cursor, each tab's line
 * ending and final break, every banner (widget dump), the dialogs shown, the
 * notices and status events, the hooks' calls; messages logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=diff_tab_open_texts"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_watch.h"
#include "core/app_events.h"
#include "core/text_encoding.h"
#include "widgets/dialog.h"
#include "gtk_side.h"
#include "widget_dump.h"

#include <glib/gstdio.h>
#include <string.h>

void c_editor_watch_set_hooks(const EditorWatchHooks* hooks);
void c_editor_watch_record(EditorTab* tab);
void c_editor_watch_retarget(EditorTab* tab);
gboolean c_editor_watch_disk_changed(EditorTab* tab, gboolean* removed_out);
gboolean c_editor_watch_is_reloading(GtkTextBuffer* buffer);
gboolean c_editor_watch_reload_tab(AppData* app, EditorTab* tab, gboolean show_notice, gchar** error_out);
void c_editor_watch_check_tab(AppData* app, EditorTab* tab, gboolean force_notify);
void c_editor_watch_check_all(AppData* app);
EditorWatchSaveAction c_editor_watch_before_save(AppData* app, EditorTab* tab);
void c_editor_watch_reload_interactive(AppData* app, EditorTab* tab);
void c_editor_watch_sync_view(EditorTab* tab);
void c_editor_watch_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define N_FILES 3
#define N_TABS  3

static gchar* root;
static GString* events;
static gint auto_answer;
static gint answer; /* next dialog: 0 first button, 1 second, 2 third, 3 Escape */

static gchar* mask(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** a = g_strsplit(text, root, -1);
    gchar* t = g_strjoinv("ROOT", a);
    g_strfreev(a);
    return t;
}

static void note(const gchar* fmt, ...) G_GNUC_PRINTF(1, 2);
static void note(const gchar* fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    gchar* t = g_strdup_vprintf(fmt, ap);
    va_end(ap);
    gchar* m = mask(t);
    g_string_append_printf(events, "[%s]", m);
    g_free(m);
    g_free(t);
}

void __wrap_diff_tab_open_texts(AppData* app, const gchar* title, const gchar* left_label, const gchar* left_path,
                                const gchar* left_text, const gchar* right_label, const gchar* right_path,
                                const gchar* right_text, const gchar* lang_hint);
void __wrap_diff_tab_open_texts(AppData* app, const gchar* title, const gchar* left_label, const gchar* left_path,
                                const gchar* left_text, const gchar* right_label, const gchar* right_path,
                                const gchar* right_text, const gchar* lang_hint) {
    (void)app;
    note("diff %s | %s %s %s | %s %s %s | %s", title, left_label, left_path, left_text, right_label, right_path,
         right_text, lang_hint);
}

static gboolean hook_auto(EditorTab* tab) {
    note("auto %s -> %d", tab->name, auto_answer);
    return auto_answer;
}

static void hook_notify(EditorTab* tab, const gchar* msg, gboolean is_error) {
    note("notify %s %s %d", tab->name, msg, is_error);
}

static void on_status(AppData* app) {
    guint serial = 0;
    gboolean undo = FALSE;
    const gchar* n = app_notice_get(app, &undo, &serial);
    /* A new notice, else the status only (the notice then is the one of
     * whichever came before: order-bound) */
    static guint last;
    if (serial != last) {
        note("status notice %d %s", undo, n);
    } else {
        note("status");
    }
    last = serial;
}

static const gchar* const TEXTS[] = {"one\ntwo\n", "one\ntwo", "one\nthree\n", "x\r\ny\r\n", "caf\xe9 au lait\n",
                                     "\x01\x02\x00\x03 bin", "", "a\nb\nc\nd\ne\nf\n", "one\ntwo\n\n", "z"};

typedef struct {
    EditorTab tab;
    GtkWidget* win;
} Tab;

static AppData* app;
static GtkWidget* win;
static Tab tabs[N_TABS];
static gint n_tabs;

static gchar* file_path(gint i) {
    return g_strdup_printf("%s/f%d.txt", root, i);
}

static void write_file(gint i, const gchar* text, gsize len) {
    gchar* p = file_path(i);
    g_file_set_contents(p, text, (gssize)len, NULL);
    g_free(p);
}

static void write_some(gint i, GString* s) {
    gint k = gtk_side_pick(G_N_ELEMENTS(TEXTS) + 1);
    if (k == G_N_ELEMENTS(TEXTS)) {
        gsize n = 2 * 1024 * 1024 + 1 + gtk_side_pick(3);
        gchar* big = g_malloc(n);
        memset(big, 'q', n);
        write_file(i, big, n);
        g_free(big);
        g_string_append_printf(s, " big f%d", i);
    } else {
        const gchar* t = TEXTS[k];
        gsize len = k == 5 ? 9 : strlen(t);
        write_file(i, t, len);
        g_string_append_printf(s, " wrote f%d text %d", i, k);
    }
}

static GtkWidget* find_dialog(GtkWidget* w) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, APP_TYPE_DIALOG) && gtk_widget_get_visible(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* d = find_dialog(c);
        if (d != NULL) return d;
    }
    return NULL;
}

static gboolean answer_dialog(gpointer data) {
    (void)data;
    if (win == NULL) return G_SOURCE_REMOVE;
    GtkWidget* d = find_dialog(win);
    if (d == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = widget_dump(d);
    gchar* m = mask(dump);
    g_string_append_printf(events, "dialog answer %d:\n%s", answer, m);
    g_free(m);
    g_free(dump);
    if (answer == 3) {
        app_dialog_response(APP_DIALOG(d), APP_RESPONSE_DELETE_EVENT);
        return G_SOURCE_CONTINUE;
    }
    GtkWidget* b = widget_dump_nth(d, GTK_TYPE_BUTTON, answer);
    if (b == NULL) {
        app_dialog_response(APP_DIALOG(d), APP_RESPONSE_DELETE_EVENT);
    } else {
        g_signal_emit_by_name(b, "clicked");
    }
    return G_SOURCE_CONTINUE;
}

/* editor_watch_check_all() visits the buffers in the order of a hash table
 * on their addresses (each side its own): its calls compared sorted */
static gboolean unordered;

static gint by_text(gconstpointer a, gconstpointer b) {
    return g_strcmp0(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void sort_events(void) {
    if (!unordered || events->len < 2 || events->str[0] != '[' || events->str[events->len - 1] != ']') return;
    gchar* inner = g_strndup(events->str + 1, events->len - 2);
    gchar** parts = g_strsplit(inner, "][", -1);
    g_free(inner);
    guint n = g_strv_length(parts);
    qsort(parts, n, sizeof(gchar*), by_text);
    gchar* joined = g_strjoinv("|", parts);
    g_string_assign(events, joined);
    g_free(joined);
    g_strfreev(parts);
}

static void state(GString* s) {
    sort_events();
    unordered = FALSE;
    for (gint i = 0; i < n_tabs; i++) {
        EditorTab* t = &tabs[i].tab;
        GtkTextIter a, b, c;
        gtk_text_buffer_get_bounds(t->buffer, &a, &b);
        gchar* text = gtk_text_buffer_get_text(t->buffer, &a, &b, TRUE);
        gtk_text_buffer_get_iter_at_mark(t->buffer, &c, gtk_text_buffer_get_insert(t->buffer));
        gchar* esc = g_strescape(text, NULL);
        gchar* path = mask(t->path);
        gchar* le = g_strescape(t->line_ending ? t->line_ending : "(null)", NULL);
        gchar* fb = g_strescape(t->final_break ? t->final_break : "(null)", NULL);
        g_string_append_printf(s, "\ntab %d %s mode %d text \"%s\" modified %d cursor %d le %s fb %s reloading %d", i,
                               path, t->mode, esc, gtk_text_buffer_get_modified(t->buffer),
                               gtk_text_iter_get_offset(&c), le, fb, CALL(editor_watch_is_reloading)(t->buffer));
        g_free(le);
        g_free(fb);
        g_free(path);
        g_free(esc);
        g_free(text);
        GtkWidget* bar = gtk_widget_get_first_child(t->container);
        if (bar != NULL && bar != t->scroll) {
            gchar* dump = widget_dump(bar);
            g_string_append_printf(s, "\n%s", dump);
            g_free(dump);
        }
    }
    g_string_append_printf(s, "\n%s%s", events->str, gtk_side_logged());
    g_string_truncate(events, 0);
}

/* The debounced check pending (struct EditorWatch: its first field) */
static gboolean check_pending(void) {
    return app != NULL && app->editor_watch != NULL && *(const guint*)app->editor_watch != 0;
}

/* At least ms, then until no check is pending for a while (a big buffer's
 * layout can hold the loop past the debounce; its idle work goes on) */
static void settle(gint ms) {
    gint64 start = g_get_monotonic_time();
    gint64 end = start + ms * 1000;
    gint64 cap = start + 8 * G_USEC_PER_SEC;
    gint quiet = 0;
    while (g_get_monotonic_time() < cap) {
        gboolean busy = g_main_context_iteration(NULL, FALSE);
        quiet = check_pending() ? 0 : quiet + 1;
        if (g_get_monotonic_time() >= end && quiet >= 20) break;
        if (!busy) g_usleep(2000);
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    gchar* side = g_strdup_printf("%s/dir%d", gtk_side_dir, gtk_side_me);
    root = g_build_filename(side, "w", NULL);
    g_free(side);
    for (guint round = 0; round < rounds; round++) {
        g_mkdir_with_parents(root, 0700);
        for (gint i = 0; i < N_FILES; i++) write_some(i, events);
        g_string_truncate(events, 0);
        app = g_new0(AppData, 1);
        win = gtk_window_new();
        app->window = GTK_WINDOW(win);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 300);
        gtk_window_present(GTK_WINDOW(win));
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        auto_answer = gtk_side_pick(2);
        gint h = gtk_side_pick(3);
        EditorWatchHooks hooks = {hook_auto, hook_notify};
        EditorWatchHooks half = {NULL, hook_notify};
        CALL(editor_watch_set_hooks)(h == 0 ? NULL : h == 1 ? &hooks : &half);
        n_tabs = 1 + gtk_side_pick(N_TABS);
        app->num_workspaces = gtk_side_pick(3);
        for (gint i = 0; i < n_tabs; i++) {
            EditorTab* t = &tabs[i].tab;
            memset(&tabs[i], 0, sizeof tabs[i]);
            t->app = app;
            gboolean split = i > 0 && gtk_side_pick(3) == 0;
            gint f = split ? -1 : gtk_side_pick(N_FILES);
            if (split) {
                EditorTab* o = &tabs[i - 1].tab;
                t->path = g_strdup(o->path);
                t->buffer = g_object_ref(o->buffer);
                t->view_passive = gtk_side_pick(2);
                t->line_ending = o->line_ending;
                t->final_break = o->final_break;
            } else {
                t->path = file_path(f);
                t->buffer = gtk_text_buffer_new(NULL);
                gchar* contents = NULL;
                gsize len = 0;
                g_file_get_contents(t->path, &contents, &len, NULL);
                if (!g_utf8_validate(contents, (gssize)len, NULL)) {
                    gchar* u = g_utf8_make_valid(contents, (gssize)len);
                    g_free(contents);
                    contents = u;
                    len = strlen(u);
                }
                t->line_ending = text_line_ending_detect(contents, len);
                t->final_break = gtk_side_pick(4) == 0 ? NULL : text_final_break(contents, len);
                len -= t->final_break ? strlen(t->final_break) : 0;
                gtk_text_buffer_set_text(t->buffer, contents, (gint)len);
                g_free(contents);
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(t->buffer, &it, gtk_side_pick(12));
                gtk_text_buffer_place_cursor(t->buffer, &it);
                gtk_text_buffer_set_modified(t->buffer, FALSE);
            }
            t->name = gtk_side_pick(5) == 0 ? NULL : g_path_get_basename(t->path);
            t->mode = MAX(gtk_side_pick(6) - 2, 0); /* Notepad (the banner) half the time */
            t->is_buffer = gtk_side_pick(5) == 0;
            t->view = gtk_text_view_new_with_buffer(t->buffer);
            t->scroll = gtk_scrolled_window_new();
            gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(t->scroll), t->view);
            gtk_widget_set_size_request(t->scroll, 150, 60);
            t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
            gtk_box_append(GTK_BOX(t->container), t->scroll);
            gtk_box_append(GTK_BOX(box), t->container);
            GList** list = gtk_side_pick(4) == 0 && app->num_workspaces > 0 ? &app->workspaces[0].editors : &app->editors;
            *list = g_list_append(*list, t);
            if (gtk_side_pick(3)) CALL(editor_watch_record)(t);
        }
        guint answering = g_timeout_add(20, answer_dialog, NULL);
        GString* s = g_string_new("start");
        state(s);
        gchar* l = g_strdup_printf("round %u start", round);
        gtk_side_record(l, s->str);
        g_free(l);
        gint steps = 6 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint ti = gtk_side_pick(n_tabs);
            EditorTab* t = &tabs[ti].tab;
            gint what = gtk_side_pick(25);
            /* disk changes the most, banner clicks, saves */
            what = what < 5 ? 0 : what >= 22 ? 11 : what >= 20 ? 14 : what - 3;
            g_string_append_printf(s, "tab %d step %d:", ti, what);
            switch (what) {
            case 0:
            case 1: {
                gint f = gtk_side_pick(N_FILES);
                const gchar* base = t->path != NULL ? strrchr(t->path, '/') : NULL;
                if (gtk_side_pick(3) && base != NULL && sscanf(base, "/f%d.txt", &f) == 1 && f >= 0 && f < N_FILES) {
                    /* the tab's own file */
                } else {
                    f = gtk_side_pick(N_FILES);
                }
                gint how = gtk_side_pick(7);
                gchar* p = file_path(f);
                gchar* away = g_strconcat(p, ".away", NULL);
                if (how == 5) {
                    /* moved away (removed), checked, back (the same stamp), checked */
                    gint r = g_rename(p, away);
                    CALL(editor_watch_check_tab)(app, t, FALSE);
                    g_rename(away, p);
                    CALL(editor_watch_check_tab)(app, t, FALSE);
                    g_string_append_printf(s, " moved away and back f%d %d", f, r == 0);
                } else if (how == 6 && gtk_side_pick(2)) {
                    g_rename(p, away);
                    g_string_append_printf(s, " moved away f%d", f);
                } else if (how == 6) {
                    gint r = g_rename(away, p);
                    g_string_append_printf(s, " moved back f%d %d", f, r == 0);
                } else if (how == 0) {
                    g_unlink(p);
                    g_string_append_printf(s, " removed f%d", f);
                } else if (how == 1) {
                    gchar* tmp = g_strconcat(p, ".new", NULL);
                    g_file_set_contents(tmp, TEXTS[gtk_side_pick(4)], -1, NULL);
                    g_rename(tmp, p);
                    g_free(tmp);
                    g_string_append_printf(s, " renamed over f%d", f);
                } else if (how == 2) {
                    /* the same bytes as the buffer */
                    GtkTextIter a, b;
                    gtk_text_buffer_get_bounds(t->buffer, &a, &b);
                    gchar* text = gtk_text_buffer_get_text(t->buffer, &a, &b, TRUE);
                    gchar* all = g_strconcat(text, t->final_break ? t->final_break : "", NULL);
                    g_usleep(2000);
                    g_file_set_contents(t->path, all, -1, NULL);
                    g_free(all);
                    g_free(text);
                    g_string_append(s, " same bytes");
                } else {
                    g_usleep(2000);
                    write_some(f, s);
                }
                g_free(away);
                g_free(p);
                if (gtk_side_pick(2)) {
                    unordered = TRUE;
                    settle(450);
                    g_string_append(s, " settled");
                }
                break;
            }
            case 2: {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(t->buffer, &it, gtk_side_pick(10));
                gtk_text_buffer_insert(t->buffer, &it, "ed", -1);
                if (gtk_side_pick(3) == 0) gtk_text_buffer_set_modified(t->buffer, FALSE);
                g_string_append(s, " edited");
                break;
            }
            case 3:
                CALL(editor_watch_record)(gtk_side_pick(10) ? t : NULL);
                g_string_append(s, " record");
                break;
            case 4: {
                gint f = gtk_side_pick(N_FILES);
                gchar* old = t->path;
                t->path = gtk_side_pick(8) == 0 ? g_strdup("") : file_path(f);
                for (gint k = 0; k < n_tabs; k++) {
                    if (k != ti && tabs[k].tab.buffer == t->buffer) {
                        g_free(tabs[k].tab.path);
                        tabs[k].tab.path = g_strdup(t->path);
                    }
                }
                g_free(old);
                CALL(editor_watch_retarget)(t);
                g_string_append_printf(s, " retarget f%d", f);
                break;
            }
            case 5: {
                gboolean removed = 7;
                gboolean null = gtk_side_pick(4) == 0;
                gboolean r = CALL(editor_watch_disk_changed)(gtk_side_pick(12) ? t : NULL, null ? NULL : &removed);
                g_string_append_printf(s, " disk changed %d removed %d", r, removed);
                break;
            }
            case 6:
            case 7: {
                gchar* err = NULL;
                gboolean null = gtk_side_pick(5) == 0;
                gboolean r = CALL(editor_watch_reload_tab)(gtk_side_pick(6) ? app : NULL, gtk_side_pick(12) ? t : NULL,
                                                           gtk_side_pick(2), null ? NULL : &err);
                gchar* m = mask(err);
                g_string_append_printf(s, " reload %d %s", r, m);
                g_free(m);
                g_free(err);
                break;
            }
            case 8:
            case 9: {
                /* twice: a conflict already reported, reported again when forced */
                gboolean force = gtk_side_pick(2);
                CALL(editor_watch_check_tab)(gtk_side_pick(10) ? app : NULL, gtk_side_pick(12) ? t : NULL, FALSE);
                CALL(editor_watch_check_tab)(app, t, force);
                g_string_append_printf(s, " check tab, again forced %d", force);
                break;
            }
            case 10:
                unordered = TRUE;
                CALL(editor_watch_check_all)(gtk_side_pick(10) ? app : NULL);
                g_string_append(s, " check all");
                break;
            case 11:
                answer = gtk_side_pick(4);
                g_string_append_printf(s, " before save %d",
                                       CALL(editor_watch_before_save)(gtk_side_pick(10) ? app : NULL, t));
                break;
            case 12:
                answer = gtk_side_pick(4);
                CALL(editor_watch_reload_interactive)(gtk_side_pick(10) ? app : NULL, t);
                g_string_append(s, " reload interactive");
                break;
            case 13:
                if (gtk_side_pick(2)) t->mode = gtk_side_pick(4);
                CALL(editor_watch_sync_view)(gtk_side_pick(10) ? t : NULL);
                g_string_append_printf(s, " sync view mode %d", t->mode);
                break;
            case 14: {
                GtkWidget* bar = gtk_widget_get_first_child(t->container);
                for (gint k = 0; k < n_tabs && (bar == t->scroll || !gtk_widget_get_visible(bar)); k++) {
                    t = &tabs[k].tab; /* a tab showing its banner */
                    bar = gtk_widget_get_first_child(t->container);
                }
                if (bar == t->scroll || bar == NULL) {
                    g_string_append(s, " no banner");
                    break;
                }
                gint k = gtk_side_pick(3);
                GtkWidget* b = widget_dump_nth(bar, GTK_TYPE_BUTTON, k);
                if (b != NULL) g_signal_emit_by_name(b, "clicked");
                g_string_append_printf(s, " banner button %d", k);
                break;
            }
            case 15:
                unordered = TRUE;
                settle(450);
                g_string_append(s, " waited");
                break;
            default:
                auto_answer = gtk_side_pick(2);
                t->mode = gtk_side_pick(4);
                g_string_append_printf(s, " auto %d mode %d", auto_answer, t->mode);
                break;
            }
            state(s);
            l = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(l, s->str);
            g_free(l);
        }
        CALL(editor_watch_free)(app);
        g_source_remove(answering);
        /* The monitors stopped: the files changed again, nothing checked */
        for (gint i = 0; i < N_FILES; i++) write_file(i, "after\n", 6);
        unordered = TRUE;
        settle(400);
        g_string_truncate(s, 0);
        g_string_append_printf(s, "watch state %d", app->editor_watch != NULL);
        state(s);
        l = g_strdup_printf("round %u freed", round);
        gtk_side_record(l, s->str);
        g_free(l);
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        win = NULL;
        g_list_free(app->editors);
        g_list_free(app->workspaces[0].editors);
        for (gint i = 0; i < n_tabs; i++) {
            g_object_unref(tabs[i].tab.buffer);
            g_free(tabs[i].tab.path);
            g_free(tabs[i].tab.name);
        }
        settle(10);
        app_events_free(app);
        g_free(app);
        for (gint i = 0; i < N_FILES; i++) {
            gchar* p = file_path(i);
            gchar* away = g_strconcat(p, ".away", NULL);
            g_unlink(p);
            g_unlink(away);
            g_free(away);
            g_free(p);
        }
    }
    CALL(editor_watch_set_hooks)(NULL);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_watch", run);
}
