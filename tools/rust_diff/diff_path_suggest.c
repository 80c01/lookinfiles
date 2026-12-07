/* Differential test of path_suggest (tools/rust_difftest.sh
 * src/widgets/path_suggest.c), run under xvfb-run. A tree of folders and
 * programs is made in a folder of the test, HOME is that folder. The old C
 * (c_path_suggest_*) and the Rust each attach to an entry in a window of
 * its own (next to a button that takes the focus away), FOLDERS or
 * PROGRAMS; then the same random steps: texts set (paths with '~', '/',
 * relative, unknown, unreadable, a folder of more than 5,000 entries,
 * names to escape in markup, the root folder) with the focus in the field or not, a
 * character added, a text then a character at once (the first listing
 * cancelled), keys
 * (Down, Up, Page Down / Up, Tab, Enter, Escape, Ctrl+Space, Ctrl+N / J /
 * P / K, a letter; with Control, Alt, Shift), the focus given or taken, a
 * row clicked, extra suggestions set (some, more than 50, duplicates) or
 * taken off, the entry destroyed (while its folder is read too) and made
 * again, every call on NULL and on an entry without suggestions. Each
 * side runs in a process of its own under a new X server of its own
 * (xvfb-run, same seed, same tree): its window is the active one, as the
 * focus needs, and an X server a first client left behind changes when a
 * popover shows. A popover GTK hides when the X server unmaps it late is
 * shown again (on_popover_visible()). Compared after each step (the listings over): the key handler's answer, the
 * entry's own activations, the extra function's calls, is_open(), the
 * suggestions and the one chosen, the entry's widget tree (the popover and
 * its rows).
 *
 * usage: run <rounds> <seed> (DIFF_SHOW set: each step's state printed;
 * DIFF_SIDE=0 or 1: that side alone, in this process, its states written
 * to DIFF_OUT, in the tree DIFF_ROOT, both made here when not set) */
#include "widgets/path_suggest.h"
#include "widget_dump.h"

#include <glib/gstdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>

void c_path_suggest_attach(GtkWidget* entry, PathSuggestKind kind);
void c_path_suggest_set_extra(GtkWidget* entry, PathSuggestExtra extra, gpointer data);
gboolean c_path_suggest_is_open(GtkWidget* entry);

static GRand* rnd;
static guint64 checks, differences;
static GString* logs[2];
static gchar* root;
static gboolean own_tree; /* the tree made by this side alone: removed at its end */
static gint me;    /* the side of this process: 0 the old C, 1 the Rust */
static FILE* out;  /* where this side writes its states */

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.4000s\n  Rust: %.4000s\n", what, round, c, r);
    }
}

static void touch(const gchar* path, gint mode) {
    g_file_set_contents(path, "#!/bin/sh\n", -1, NULL);
    g_chmod(path, mode);
}

static void make_tree(void) {
    root = g_dir_make_tmp("path-suggest-XXXXXX", NULL);
    static const gchar* const DIRS[] = {"alpha", "alphabet", "Alpine", "beta", "Bêta é", ".hidden", "spa ce", "a&b<c>",
                                        "bin", "bin/sub", "bin/venv", "bin/venv/bin", "many", "locked", "locked/in"};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* p = g_build_filename(root, DIRS[i], NULL);
        g_mkdir(p, 0755);
        g_free(p);
    }
    static const gchar* const FILES[] = {"bin/python3", "bin/python3.11", "bin/pip", "bin/tool", "bin/zz", "bin/venv/bin/python",
                                         "alpha/run.sh"};
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* p = g_build_filename(root, FILES[i], NULL);
        touch(p, 0755);
        g_free(p);
    }
    gchar* p = g_build_filename(root, "bin/notes.txt", NULL);
    touch(p, 0644);
    g_free(p);
    p = g_build_filename(root, "bin/python", NULL);
    if (symlink("python3", p) != 0) g_printerr("no link\n");
    g_free(p);
    p = g_build_filename(root, "bin/broken", NULL);
    if (symlink("nowhere", p) != 0) g_printerr("no link\n");
    g_free(p);
    p = g_build_filename(root, "bin/dirlink", NULL);
    if (symlink("sub", p) != 0) g_printerr("no link\n");
    g_free(p);
    for (gint i = 0; i < 5100; i++) {
        gchar* name = g_strdup_printf("%s/many/d%04d", root, i);
        g_mkdir(name, 0755);
        g_free(name);
    }
    p = g_build_filename(root, "locked", NULL);
    g_chmod(p, 0);
    g_free(p);
}

static void remove_tree(const gchar* path) {
    g_chmod(path, 0755);
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* p = g_build_filename(path, name, NULL);
            if (g_file_test(p, G_FILE_TEST_IS_DIR) && !g_file_test(p, G_FILE_TEST_IS_SYMLINK)) {
                remove_tree(p);
            } else {
                g_unlink(p);
            }
            g_free(p);
        }
        g_dir_close(d);
    }
    g_rmdir(path);
}

/* A text to type: "@" stands for the tree's folder */
static gchar* some_text(void) {
    static const gchar* const TEXTS[] = {"", "~", "~/", "~/al", "~/AL", "~/b", "~/Bê", "~/a&", "~/.h", "~/sp", "~/zz",
                                         "@/", "@/bin/", "@/bin/py", "@/bin/p", "@/bin/sub", "@/bin/venv/bin/",
                                         "@/many/", "@/many/d50", "@/locked/", "@/locked/i", "/nonexistent/x", "relative",
                                         "@/alpha/../be", "@//", "@/alpha", "@/alpha/", "~/bin/t", "@/bin/dirl",
                                         "~/many/d4", "/", "/u"};
    const gchar* t = TEXTS[pick(G_N_ELEMENTS(TEXTS))];
    if (t[0] != '@') return g_strdup(t);
    return g_strconcat(root, t + 1, NULL);
}

/* The extra suggestions: data's low bit is the side, the rest the mode */
static void extra(const gchar* text, gboolean is_path, GPtrArray* out, gpointer data) {
    gint mode = GPOINTER_TO_INT(data) >> 1;
    g_string_append_printf(logs[GPOINTER_TO_INT(data) & 1], "[extra %s %d (%u)]", text, is_path, out->len);
    switch (mode) {
    case 0: break;
    case 1:
        g_ptr_array_add(out, g_strdup("~/alpha"));
        g_ptr_array_add(out, g_strdup("extra one"));
        g_ptr_array_add(out, g_strdup("/x/y/"));
        g_ptr_array_add(out, g_strdup("extra one"));
        g_ptr_array_add(out, g_strdup("python3.12"));
        break;
    default:
        for (gint i = 0; i < 60; i++) g_ptr_array_add(out, g_strdup_printf("e%d%s", i, i % 7 == 0 ? "/" : ""));
        break;
    }
}

static void on_entry_activate(GtkEntry* entry, gpointer data) {
    (void)entry;
    g_string_append(logs[GPOINTER_TO_INT(data)], "[entry activate]");
}

static GtkEventController* controller(GtkWidget* w, GType type) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* box;
    GtkWidget* entry; /* NULL once destroyed */
    GtkWidget* button;
} Side;

static gboolean reshow(gpointer data) {
    if (gtk_widget_get_parent(data) != NULL) gtk_popover_popup(data);
    g_object_unref(data);
    return G_SOURCE_REMOVE;
}

/* A popover hidden by GTK, not by the module: its surface unmapped by the
 * X server while it was shown (an unmapping that came back after it was
 * shown again; at random, in both sides alike). GTK hides it from the
 * surface's "notify::mapped", so an emission on the surface is under way;
 * the module's own popdown unmaps it before telling. Shown again. */
static void on_popover_visible(GObject* object, GParamSpec* pspec, gpointer data) {
    (void)pspec;
    (void)data;
    GtkWidget* popover = GTK_WIDGET(object);
    if (gtk_widget_get_visible(popover)) return;
    GdkSurface* surface = gtk_native_get_surface(GTK_NATIVE(popover));
    if (surface != NULL && g_signal_get_invocation_hint(surface) != NULL) {
        if (g_getenv("DIFF_SHOW") != NULL) g_printerr("popover hidden by GTK: shown again\n");
        g_idle_add(reshow, g_object_ref(popover));
    }
}

static void attach(Side* s, gint k, PathSuggestKind kind) {
    s->entry = gtk_entry_new();
    g_signal_connect(s->entry, "activate", G_CALLBACK(on_entry_activate), GINT_TO_POINTER(k));
    gtk_box_prepend(GTK_BOX(s->box), s->entry);
    (k == 0 ? c_path_suggest_attach : path_suggest_attach)(s->entry, kind);
    for (GtkWidget* c = gtk_widget_get_first_child(s->entry); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) g_signal_connect(c, "notify::visible", G_CALLBACK(on_popover_visible), NULL);
    }
}

/* The suggestion popover's list view (NULL: none) */
static GtkWidget* list_of(GtkWidget* entry) {
    for (GtkWidget* c = gtk_widget_get_first_child(entry); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_POPOVER(c)) continue;
        GtkWidget* scroll = gtk_popover_get_child(GTK_POPOVER(c));
        return scroll != NULL ? gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(scroll)) : NULL;
    }
    return NULL;
}

/* The main loop run until the listings in threads are over: 120 ms (the
 * popover's frame clock keeps the loop busy, so no quiet moment to wait
 * for; a listing, even of 5,000 entries, takes a few ms) */
static void settle(Side* sides) {
    /* The X server's answers first: a popover hidden then shown again once
     * a folder is read would else be hidden by GTK when the unmapping of the
     * first comes back late (the GDK source runs before the listing's
     * callback when both are ready) */
    gdk_display_sync(gdk_display_get_default());
    gint64 end = g_get_monotonic_time() + 120000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    widget_dump_frames(sides[me].win, 2);
    for (gint i = 0; i < 5; i++) g_main_context_iteration(NULL, FALSE);
}

/* The text of a two-step change: text2 when it names a folder without its
 * '/' (the character added may then be one), else text */
static const gchar* pick_side_text(const gchar* text, const gchar* text2) {
    return text2[0] != '\0' && !g_str_has_suffix(text2, "/") ? text2 : text;
}

/* text put in the field. set_text() first empties it ("changed" twice):
 * the popover then hidden and shown again in one go, and the unmapping of
 * the first, coming back from the X server after the second, hides it
 * (GTK hides a popover whose surface is unmapped), for the old C and the
 * Rust alike, at random. Emptied first, the loop run, then the text. */
static void set_text(Side* sides, Side* s, const gchar* text) {
    if (gtk_editable_get_text(GTK_EDITABLE(s->entry))[0] != '\0') {
        gtk_editable_set_text(GTK_EDITABLE(s->entry), "");
        settle(sides);
    }
    gtk_editable_set_text(GTK_EDITABLE(s->entry), text);
}

static gchar* state(Side* s, gint k) {
    GString* out = g_string_new(logs[k]->str);
    if (s->entry == NULL) {
        g_string_append(out, "\nno entry");
        return g_string_free(out, FALSE);
    }
    g_string_append_printf(out, "\nopen %d pos %d focus %d\n",
                           (k == 0 ? c_path_suggest_is_open : path_suggest_is_open)(s->entry),
                           gtk_editable_get_position(GTK_EDITABLE(s->entry)),
                           gtk_event_controller_focus_contains_focus(
                               GTK_EVENT_CONTROLLER_FOCUS(controller(s->entry, GTK_TYPE_EVENT_CONTROLLER_FOCUS))));
    GtkWidget* list = list_of(s->entry);
    if (list != NULL) {
        GtkSelectionModel* model = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        g_string_append_printf(out, "chosen %u:", gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)));
        for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(model)); i++) {
            GtkStringObject* o = g_list_model_get_item(G_LIST_MODEL(model), i);
            g_string_append_printf(out, " [%s]", gtk_string_object_get_string(o));
            g_object_unref(o);
        }
        g_string_append_c(out, '\n');
    }
    gchar* tree = widget_dump(s->entry);
    g_string_append(out, tree);
    g_free(tree);
    return g_string_free(out, FALSE);
}

static void test_one(guint round) {
    Side sides[2];
    PathSuggestKind kind = pick(2) ? PATH_SUGGEST_PROGRAMS : PATH_SUGGEST_FOLDERS;
    for (gint k = me; k == me; k++) {
        Side* s = &sides[k];
        s->box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        s->button = gtk_button_new_with_label("other");
        gtk_box_append(GTK_BOX(s->box), s->button);
        gtk_widget_set_size_request(s->box, 400, 300);
        s->win = widget_dump_window(s->box);
        attach(s, k, kind);
        gtk_widget_grab_focus(s->entry);
    }
    settle(sides);
    for (gint step = 1 + pick(30); step > 0; step--) {
        gint what = pick(14);
        gchar* text = some_text();
        gchar* text2 = some_text();
        static const guint KEYS[] = {GDK_KEY_Down, GDK_KEY_KP_Down, GDK_KEY_Up,     GDK_KEY_KP_Up,     GDK_KEY_Page_Down,
                                     GDK_KEY_Page_Up, GDK_KEY_Tab,  GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_Escape,
                                     GDK_KEY_space, GDK_KEY_n,      GDK_KEY_J,      GDK_KEY_p,         GDK_KEY_k,
                                     GDK_KEY_a,     GDK_KEY_KP_Page_Down, GDK_KEY_ISO_Enter, GDK_KEY_KP_Tab};
        guint keyval = KEYS[pick(G_N_ELEMENTS(KEYS))];
        gint m = pick(8);
        GdkModifierType mods = m < 4 ? 0 : m < 6 ? GDK_CONTROL_MASK : m == 6 ? GDK_ALT_MASK : GDK_SHIFT_MASK;
        if (pick(4) == 0) mods |= GDK_LOCK_MASK; /* not a modifier here */
        gint row = pick(12) - 1;
        gint mode = pick(4);
        gboolean focused = pick(4) != 0;
        PathSuggestKind new_kind = pick(2) ? PATH_SUGGEST_PROGRAMS : PATH_SUGGEST_FOLDERS;
        gint target = pick(6);
        static const gchar* const ADDS[] = {"a", "/", "l", "p", "ê", "y"};
        const gchar* add = ADDS[pick(G_N_ELEMENTS(ADDS))];
        static const guint MOVES[] = {GDK_KEY_Down,    GDK_KEY_Page_Down, GDK_KEY_Page_Up,
                                      GDK_KEY_KP_Page_Down, GDK_KEY_KP_Down, GDK_KEY_KP_Up};
        guint move = MOVES[pick(G_N_ELEMENTS(MOVES))];
        for (gint k = me; k == me; k++) {
            Side* s = &sides[k];
            g_string_truncate(logs[k], 0);
            if (s->entry == NULL && what != 9) what = 9;
            switch (what) {
            case 0:
            case 1:
            case 2:
                if (focused) gtk_widget_grab_focus(s->entry);
                set_text(sides, s, text);
                gtk_editable_set_position(GTK_EDITABLE(s->entry), -1);
                break;
            case 3:
                gtk_editable_set_position(GTK_EDITABLE(s->entry), -1);
                gtk_editable_insert_text(GTK_EDITABLE(s->entry), add, -1,
                                         &(gint){gtk_editable_get_position(GTK_EDITABLE(s->entry))});
                break;
            case 4:
                /* The first listing cancelled: a character added at once
                 * ('/' after a folder's name: another folder read) */
                gtk_widget_grab_focus(s->entry);
                set_text(sides, s, pick_side_text(text, text2));
                gtk_editable_set_position(GTK_EDITABLE(s->entry), -1);
                gtk_editable_insert_text(GTK_EDITABLE(s->entry), add, -1,
                                         &(gint){gtk_editable_get_position(GTK_EDITABLE(s->entry))});
                break;
            case 5:
            case 6:
            case 7: {
                gboolean handled = FALSE;
                GtkEventController* keys = controller(s->entry, GTK_TYPE_EVENT_CONTROLLER_KEY);
                g_signal_emit_by_name(keys, "key-pressed", keyval, 0, mods, &handled);
                g_string_append_printf(logs[k], "[key %d]", handled);
                /* Not handled: the field's own key handling (Enter activates it) */
                if (!handled && (keyval == GDK_KEY_Return || keyval == GDK_KEY_KP_Enter || keyval == GDK_KEY_ISO_Enter) &&
                    mods == 0)
                    g_signal_emit_by_name(s->entry, "activate");
                break;
            }
            case 8:
                if (focused) gtk_widget_grab_focus(s->entry);
                else gtk_widget_grab_focus(s->button);
                break;
            case 9:
                if (s->entry != NULL) {
                    /* Destroyed (while a listing runs too). The focus is
                     * taken first: an entry removed with the focus outlives
                     * its removal, and its listing then popped the popover
                     * up out of the window: the old C crashed (the Rust
                     * shows nothing then, see tests/test_path_suggest.c) */
                    if (focused) {
                        gtk_widget_grab_focus(s->entry);
                        set_text(sides, s, text);
                    }
                    gtk_widget_grab_focus(s->button);
                    gtk_box_remove(GTK_BOX(s->box), s->entry);
                    s->entry = NULL;
                } else {
                    attach(s, k, new_kind);
                    gtk_widget_grab_focus(s->entry);
                }
                break;
            case 10: {
                GtkWidget* list = list_of(s->entry);
                guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
                if (row >= 0 && (guint)row < n) g_signal_emit_by_name(list, "activate", (guint)row);
                break;
            }
            case 11: {
                GtkWidget* e = target == 0 ? NULL : target == 1 ? s->button : s->entry;
                (k == 0 ? c_path_suggest_set_extra : path_suggest_set_extra)(e, mode == 3 ? NULL : extra,
                                                                              GINT_TO_POINTER(k | (mode << 1)));
                break;
            }
            case 12: {
                GtkWidget* e = target == 0 ? NULL : target == 1 ? s->button : s->entry;
                g_string_append_printf(logs[k], "[is_open %d]", (k == 0 ? c_path_suggest_is_open : path_suggest_is_open)(e));
                break;
            }
            default:
                /* Ctrl+Space then a move (Down, Page Down / Up, keypad keys) */
                if (gtk_editable_get_text(GTK_EDITABLE(s->entry))[0] == '\0') {
                    /* Something to suggest: the home folder's entries, hidden */
                    gtk_widget_grab_focus(s->entry);
                    set_text(sides, s, "~/");
                    settle(sides);
                    gboolean handled = FALSE;
                    g_signal_emit_by_name(controller(s->entry, GTK_TYPE_EVENT_CONTROLLER_KEY), "key-pressed",
                                          GDK_KEY_Escape, 0, 0, &handled);
                    settle(sides);
                }
                for (gint i = 0; i < 2; i++) {
                    gboolean handled = FALSE;
                    GtkEventController* keys = controller(s->entry, GTK_TYPE_EVENT_CONTROLLER_KEY);
                    g_signal_emit_by_name(keys, "key-pressed", i == 0 ? GDK_KEY_space : move, 0,
                                          i == 0 ? GDK_CONTROL_MASK : 0, &handled);
                    g_string_append_printf(logs[k], "[key %d]", handled);
                    if (i == 0) settle(sides); /* the folder read: the move acts on its suggestions */
                }
                break;
            }
        }
        if (g_getenv("DIFF_SHOW") != NULL) g_printerr("doing step %d\n", what);
        settle(sides);
        gchar* st = state(&sides[me], me);
        if (g_getenv("DIFF_SHOW") != NULL) g_print("step %d round %u: %s\n", what, round, st);
        fprintf(out, "step %d round %u%c%s%c", what, round, 1, st, 2);
        fflush(out);
        g_free(st);
        g_free(text);
        g_free(text2);
    }
    for (gint k = me; k == me; k++) gtk_window_destroy(GTK_WINDOW(sides[k].win));
    widget_dump_settle();
}

/* One side's run, its states written to path */
static void run_side(gint side, guint rounds, guint32 seed, const gchar* path) {
    me = side;
    out = fopen(path, "w");
    if (!widget_dump_init()) {
        g_printerr("no display: run under xvfb-run\n");
        exit(2);
    }
    logs[0] = g_string_new(NULL);
    logs[1] = g_string_new(NULL);
    rnd = g_rand_new_with_seed(seed);
    g_rand_int(rnd);
    for (guint round = 0; round < rounds; round++) test_one(round);
    fclose(out);
    if (own_tree) remove_tree(root);
    exit(0);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (g_getenv("DIFF_SIDE") != NULL) {
        /* One side alone, in this process (a debugger can run it) */
        if (g_getenv("DIFF_ROOT") != NULL) {
            root = g_strdup(g_getenv("DIFF_ROOT"));
        } else {
            make_tree();
            own_tree = TRUE;
        }
        g_setenv("HOME", root, TRUE);
        const gchar* to = g_getenv("DIFF_OUT");
        run_side(atoi(g_getenv("DIFF_SIDE")), rounds, (guint32)atoi(argv[2]), to != NULL ? to : "/dev/null");
    }
    make_tree();
    /* GTK's caches and settings out of HOME (the tree): the first side
     * would leave a .cache the second one lists */
    gchar* xdg = g_strconcat(root, "-xdg", NULL);
    g_mkdir(xdg, 0700);
    static const gchar* const XDG[] = {"XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"};
    for (guint i = 0; i < G_N_ELEMENTS(XDG); i++) {
        gchar* dir = g_build_filename(xdg, XDG[i], NULL);
        g_setenv(XDG[i], dir, TRUE);
        g_free(dir);
    }
    gchar* paths[2];
    gchar* texts[2];
    /* Each side in a process and an X server of its own */
    for (gint k = 0; k < 2; k++) {
        paths[k] = g_strdup_printf("%s-side%d", root, k);
        gchar* side = g_strdup_printf("%d", k);
        gchar** env = g_get_environ();
        env = g_environ_setenv(env, "DIFF_SIDE", side, TRUE);
        env = g_environ_setenv(env, "DIFF_OUT", paths[k], TRUE);
        env = g_environ_setenv(env, "DIFF_ROOT", root, TRUE);
        gchar* args[] = {"xvfb-run", "-a", argv[0], argv[1], argv[2], NULL};
        gint status = 0;
        GError* error = NULL;
        if (!g_spawn_sync(NULL, args, env, G_SPAWN_SEARCH_PATH | G_SPAWN_CHILD_INHERITS_STDIN, NULL, NULL, NULL, NULL,
                          &status, &error)) {
            g_print("side %d not run: %s\n", k, error->message);
            g_clear_error(&error);
        } else if (!g_spawn_check_wait_status(status, NULL)) {
            g_print("side %d ended badly (status %d)\n", k, status);
        }
        g_strfreev(env);
        g_free(side);
        texts[k] = NULL;
        g_file_get_contents(paths[k], &texts[k], NULL, NULL);
        if (texts[k] == NULL) texts[k] = g_strdup("");
        g_unlink(paths[k]);
    }
    gchar** rec[2] = {g_strsplit(texts[0], "\002", -1), g_strsplit(texts[1], "\002", -1)};
    guint n0 = g_strv_length(rec[0]), n1 = g_strv_length(rec[1]);
    for (guint i = 0; i < MAX(n0, n1); i++) {
        const gchar* a = i < n0 ? rec[0][i] : "(missing)";
        const gchar* b = i < n1 ? rec[1][i] : "(missing)";
        const gchar* sep = strchr(a, 1);
        gchar* label = sep != NULL ? g_strndup(a, (gsize)(sep - a)) : g_strdup("record");
        same(label, i, a, b);
        g_free(label);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    remove_tree(root);
    remove_tree(xdg);
    return differences == 0 ? 0 : 1;
}
