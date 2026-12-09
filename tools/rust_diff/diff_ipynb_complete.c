/* Differential test of ipynb_complete (tools/rust_difftest.sh
 * src/jupyter/ipynb_complete.c, with EXTRA_CFLAGS of the renames below and
 * --wrap=ipynb_tab_set_status in EXTRA_LDFLAGS), on the frame of
 * gtk_side.h and ipynb_side.h.
 *
 * ipynb_tab_set_status() is wrapped and logs. Each round: a tab over one of
 * the notebooks of ipynb_side.h (code cells added at times), the side's
 * ipynb_complete_attach() on each code cell's view, and a kernel: none, or
 * a real one (ipynb_kernel.h) running a bridge that says it is idle, busy,
 * starting or nothing, and reads the requests without answering them (the
 * harness answers in their place). Random steps: a view focused (code,
 * Markdown, none), the cursor put somewhere or a selection made, text typed
 * at the cursor (letters, a capital, a dot, a space, a newline, not ASCII),
 * a character erased, the keys (Tab, Ctrl+Space, Up, Down, Page Up / Down,
 * Enter, Escape, Left, Right, Home, End, letters, Shift+Tab, with other
 * modifiers), the answer to the request awaited or to another one (no
 * match, one, a few, more than the list shows; kinds known, unknown or
 * empty; start and end at the word, before it, past the code, negative), a
 * row of the list activated, hide, release, the cells built again (the
 * view asked from destroyed), a wait. Compared after each step: the results,
 * each code view's text, cursor and selection, the focused view, the calls
 * logged, the fields of IpynbComplete (copied below) and the list (its
 * matches, the selected row, the popover's widget tree and where it
 * points); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"
#include "jupyter/ipynb_kernel.h"

void c_ipynb_complete_attach(IpynbTab* t, GtkWidget* view);
gboolean c_ipynb_complete_key(IpynbTab* t, guint keyval, GdkModifierType mods);
void c_ipynb_complete_reply(IpynbTab* t, guint request, const gchar* const* matches, const gchar* const* kinds,
                            gint start, gint end);
void c_ipynb_complete_hide(IpynbTab* t);
void c_ipynb_complete_release(IpynbTab* t);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* struct IpynbComplete of both sides */
struct IpynbComplete {
    GtkWidget* popover;
    GtkWidget* list;
    GtkStringList* shown;
    GtkSingleSelection* selection;
    GtkWidget* view;
    guint serial;
    guint waiting;
    gint request_cursor;
    gint request_chars;
    gboolean visible;
    gboolean applying;
    gchar** matches;
    GHashTable* kinds;
    gint start, end;
};
typedef IpynbComplete Complete;

void __wrap_ipynb_tab_set_status(IpynbTab* t, const gchar* text, gboolean error) {
    (void)t;
    IPYNB_LOG("status(%s, %d) ", text, error);
}

static void attach_all(IpynbTab* t) {
    for (guint i = 0; i < t->views->len; i++) {
        if (ipynb_doc_cell_type(t->doc, i) == IPYNB_CELL_CODE) CALL(ipynb_complete_attach)(t, g_ptr_array_index(t->views, i));
    }
}

static gint focused_index(IpynbTab* t) {
    GtkRoot* root = gtk_widget_get_root(t->root);
    GtkWidget* focus = root != NULL ? gtk_root_get_focus(root) : NULL;
    for (guint i = 0; i < t->views->len; i++) {
        if (g_ptr_array_index(t->views, i) == focus) return (gint)i;
    }
    return focus == NULL ? -1 : -2;
}

static gchar* state_text(gpointer data) {
    IpynbTab* t = data;
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < t->views->len; i++) {
        GtkTextBuffer* b = gtk_text_view_get_buffer(g_ptr_array_index(t->views, i));
        GtkTextIter start, end;
        gtk_text_buffer_get_bounds(b, &start, &end);
        gchar* text = gtk_text_buffer_get_text(b, &start, &end, TRUE);
        gtk_text_buffer_get_selection_bounds(b, &start, &end);
        g_string_append_printf(s, "view %u [%s] sel %d..%d\n", i, text, gtk_text_iter_get_offset(&start),
                               gtk_text_iter_get_offset(&end));
        g_free(text);
    }
    g_string_append_printf(s, "kernel %d focus %d status [%s] error %d\n",
                           t->kernel != NULL ? (gint)ipynb_kernel_get_state(t->kernel) : -1, focused_index(t), gtk_label_get_text(GTK_LABEL(t->status)),
                           gtk_widget_has_css_class(t->status, "ipynb-error"));
    Complete* c = t->complete;
    if (c == NULL) {
        g_string_append(s, "complete NULL\n");
        return g_string_free(s, FALSE);
    }
    gint view = -1;
    for (guint i = 0; i < t->views->len; i++) {
        if (g_ptr_array_index(t->views, i) == c->view) view = (gint)i;
    }
    g_string_append_printf(s, "complete view %d%s serial %u waiting %u cursor %d chars %d visible %d applying %d "
                              "start %d end %d kinds %u\nmatches",
                           view, c->view != NULL && view < 0 ? "(other)" : "", c->serial, c->waiting,
                           c->request_cursor, c->request_chars, c->visible, c->applying, c->start, c->end,
                           g_hash_table_size(c->kinds));
    for (guint i = 0; c->matches != NULL && c->matches[i] != NULL; i++) g_string_append_printf(s, " %s", c->matches[i]);
    g_string_append(s, "\n");
    if (c->popover != NULL) {
        guint n = g_list_model_get_n_items(G_LIST_MODEL(c->shown));
        g_string_append_printf(s, "shown %u selected %u:", n, gtk_single_selection_get_selected(c->selection));
        for (guint i = 0; i < n; i++) g_string_append_printf(s, " %s", gtk_string_list_get_string(c->shown, i));
        GdkRectangle r = {0, 0, 0, 0};
        gboolean pointing = gtk_popover_get_pointing_to(GTK_POPOVER(c->popover), &r);
        g_string_append_printf(s, "\npopover visible %d pointing %d %d,%d %dx%d parent-root %d\n",
                               gtk_widget_get_visible(c->popover), pointing, r.x, r.y, r.width, r.height,
                               gtk_widget_get_parent(c->popover) == t->root);
        gchar* dump = ipynb_side_dump(c->popover);
        g_string_append(s, dump);
        g_free(dump);
    }
    return g_string_free(s, FALSE);
}

static void state(IpynbTab* t, GString* s) {
    gchar* text = state_text(t);
    g_string_append(s, text);
    g_free(text);
    g_string_append_printf(s, "calls: %s\n", ipynb_calls->str);
    g_string_truncate(ipynb_calls, 0);
}

/* A kernel whose bridge says what (NULL: nothing), then reads its stdin */
static IpynbKernel* kernel_new(const gchar* what) {
    IpynbKernel* k = ipynb_kernel_new(NULL, NULL);
    gchar* script = what != NULL ? g_strdup_printf("printf '%%s\\n' '{\"ev\": \"status\", \"state\": \"%s\"}'; cat > /dev/null", what)
                                 : g_strdup("cat > /dev/null");
    const gchar* argv[] = {"sh", "-c", script, NULL};
    GError* error = NULL;
    if (!ipynb_kernel_start(k, argv, NULL, "", gtk_side_dir, &error)) g_error("bridge: %s", error->message);
    g_free(script);
    gint want = what == NULL ? IPYNB_KERNEL_STARTING
              : strcmp(what, "idle") == 0 ? IPYNB_KERNEL_IDLE
              : strcmp(what, "busy") == 0 ? IPYNB_KERNEL_BUSY
                                          : IPYNB_KERNEL_STARTING;
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while ((gint)ipynb_kernel_get_state(k) != want && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    return k;
}

static const gchar* const WORDS[] = {"print", "prin", "pr", "Print", "printf", "pandas", "path", "x", "xs", "x_1",
                                     "élan", "Élan", "_private", "os.path", "a b", "", "zzz", "p\xff", "pa", "os", "abs", "b"};
static const gchar* const KINDS[] = {"function", "class", "module", "instance", "keyword", "statement", "param",
                                     "property", "path", "magic", "", "other"};

static void reply(IpynbTab* t, GString* s) {
    Complete* c = t->complete;
    guint waiting = c != NULL ? c->waiting : 0;
    guint serial = c != NULL ? c->serial : 0;
    gint how = gtk_side_pick(8);
    guint request = how < 5 ? waiting : how == 5 ? serial : how == 6 ? 0 : serial + 1;
    gint n = gtk_side_pick(6);
    gint count = n == 0 ? 0 : n == 1 ? 1 : n == 5 ? 150 + gtk_side_pick(120) : 2 + gtk_side_pick(8);
    GPtrArray* matches = g_ptr_array_new_with_free_func(g_free);
    GPtrArray* kinds = g_ptr_array_new();
    for (gint i = 0; i < count; i++) {
        const gchar* w = GTK_SIDE_SOME(WORDS);
        g_ptr_array_add(matches, count > 20 ? g_strdup_printf("%s%d", w, i) : g_strdup(w));
        g_ptr_array_add(kinds, (gpointer)GTK_SIDE_SOME(KINDS));
    }
    g_ptr_array_add(matches, NULL);
    g_ptr_array_add(kinds, NULL);
    gint cursor = c != NULL ? c->request_cursor : 0;
    gint where = gtk_side_pick(6);
    gint start = where < 3 ? cursor - gtk_side_pick(4) : where == 3 ? cursor + gtk_side_pick(3) : where == 4 ? -5 : 9999;
    gint end = gtk_side_pick(3) == 0 ? cursor + gtk_side_pick(4) - 1 : cursor;
    g_string_append_printf(s, "reply %u (waiting %u) %d matches %d..%d", request, waiting, count, start, end);
    CALL(ipynb_complete_reply)(t, request, (const gchar* const*)matches->pdata, (const gchar* const*)kinds->pdata,
                               start, end);
    g_ptr_array_unref(matches);
    g_ptr_array_unref(kinds);
}

/* The answer a kernel would give at the cursor of v: matches going on from
 * the word before it (and a few others), start at the word */
/* reply_word(): the kernel's word goes on past the cursor */
static gboolean past_cursor;

static void reply_word(IpynbTab* t, GtkWidget* v, GString* s) {
    Complete* c = t->complete;
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(v));
    GtkTextIter at, word;
    gtk_text_buffer_get_iter_at_mark(b, &at, gtk_text_buffer_get_insert(b));
    word = at;
    while (!gtk_text_iter_starts_line(&word)) {
        GtkTextIter before = word;
        gtk_text_iter_backward_char(&before);
        if (g_unichar_isspace(gtk_text_iter_get_char(&before))) break;
        word = before;
    }
    gchar* typed = gtk_text_iter_get_slice(&word, &at);
    static const gchar* const TAILS[] = {"", "a", "_x", "Bc", "int", "ath", "é"};
    GPtrArray* matches = g_ptr_array_new_with_free_func(g_free);
    GPtrArray* kinds = g_ptr_array_new();
    gint n = gtk_side_pick(3) == 0 ? 1 : gtk_side_pick(5) == 0 ? 120 + gtk_side_pick(150) : 2 + gtk_side_pick(16);
    for (gint i = 0; i < n; i++) {
        gint k = gtk_side_pick(8);
        gchar* m = k == 7 ? g_strdup(GTK_SIDE_SOME(WORDS))
                 : k == 6 ? g_utf8_strup(typed, -1)
                          : g_strconcat(typed, TAILS[k], NULL);
        g_ptr_array_add(matches, m);
        g_ptr_array_add(kinds, (gpointer)GTK_SIDE_SOME(KINDS));
    }
    g_ptr_array_add(matches, NULL);
    g_ptr_array_add(kinds, NULL);
    gint start = gtk_text_iter_get_offset(&word) - (gtk_side_pick(6) == 0 ? 1 : 0);
    /* As the kernel saw the code: at the cursor of the request, or past it */
    gint end = (c != NULL ? c->request_cursor : gtk_text_iter_get_offset(&at)) + (past_cursor || gtk_side_pick(3) == 0 ? 1 + gtk_side_pick(2) : 0);
    guint request = c != NULL ? c->waiting : 0;
    if (gtk_side_pick(8) == 0 && c != NULL) request = c->serial;
    g_string_append_printf(s, "reply_word %u [%s] %d matches %d..%d; ", request, typed, n, start, end);
    g_free(typed);
    CALL(ipynb_complete_reply)(t, request, (const gchar* const*)matches->pdata, (const gchar* const*)kinds->pdata,
                               start, end);
    g_ptr_array_unref(matches);
    g_ptr_array_unref(kinds);
}

/* Typed in v at its cursor, or erased */
static void edit(GtkWidget* v, GString* s) {
    static const gchar* const TYPED[] = {"p", "r", "i", "a", "_", "P", "B", ".", " ", "é", "x"};
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(v));
    if (gtk_side_pick(4) == 0) {
        GtkTextIter at;
        gtk_text_buffer_get_iter_at_mark(b, &at, gtk_text_buffer_get_insert(b));
        gtk_text_buffer_backspace(b, &at, TRUE, TRUE);
        g_string_append(s, "backspace; ");
    } else {
        const gchar* text = GTK_SIDE_SOME(TYPED);
        gtk_text_buffer_insert_at_cursor(b, text, -1);
        g_string_append_printf(s, "typed [%s]; ", text);
    }
}

static GtkWidget* pick_view(IpynbTab* t) {
    if (t->views->len == 0) return NULL;
    gint f = focused_index(t);
    if (f >= 0 && gtk_side_pick(4) != 0) return g_ptr_array_index(t->views, f);
    return g_ptr_array_index(t->views, gtk_side_pick((gint)t->views->len));
}

/* A code view, or NULL */
static GtkWidget* code_view(IpynbTab* t) {
    GPtrArray* code = g_ptr_array_new();
    for (guint i = 0; i < t->views->len; i++) {
        if (ipynb_doc_cell_type(t->doc, i) == IPYNB_CELL_CODE) g_ptr_array_add(code, g_ptr_array_index(t->views, i));
    }
    GtkWidget* v = code->len > 0 ? g_ptr_array_index(code, gtk_side_pick((gint)code->len)) : NULL;
    g_ptr_array_unref(code);
    return v;
}

static void run(guint rounds) {
    ipynb_calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win;
        IpynbTab* t = ipynb_side_tab(&win, (guint)gtk_side_pick(4));
        for (gint k = gtk_side_pick(3) == 0 ? 0 : 1 + gtk_side_pick(3); k > 0; k--) {
            guint at = (guint)gtk_side_pick((gint)ipynb_doc_n_cells(t->doc) + 1);
            ipynb_doc_insert_cell(t->doc, at, gtk_side_pick(4) == 0 ? IPYNB_CELL_MARKDOWN : IPYNB_CELL_CODE);
            ipynb_doc_set_source(t->doc, at, GTK_SIDE_SOME(((const gchar* const[]){"pr", "import os\nos.pa", "", "x = 1\nx", "a.b"})));
        }
        ipynb_side_build_cells(t);
        attach_all(t);
        static const gchar* const KERNELS[] = {"idle", "idle", "idle", "idle", "idle", "idle", "busy", "busy", "starting", NULL};
        gint which = gtk_side_pick(11);
        t->kernel = which < 10 ? kernel_new(KERNELS[which]) : NULL;
        gtk_side_set_state(state_text, t);
        gtk_side_settle(win);
        GString* s = g_string_new(NULL);
        gint steps = 8 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(28);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0: { /* focus */
                gint v = gtk_side_pick((gint)t->views->len + 1);
                GtkWidget* code = gtk_side_pick(3) != 0 ? code_view(t) : NULL;
                if (code != NULL) {
                    gtk_widget_grab_focus(code);
                    v = -1;
                } else if (v < (gint)t->views->len) {
                    gtk_widget_grab_focus(g_ptr_array_index(t->views, v));
                } else {
                    gtk_widget_grab_focus(t->undo_button);
                }
                g_string_append_printf(s, "focus %d", v);
                break;
            }
            case 1:
            case 2: { /* the cursor, a selection */
                GtkWidget* v = pick_view(t);
                if (v == NULL) break;
                GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(v));
                gint n = gtk_text_buffer_get_char_count(b);
                gint at = gtk_side_pick(3) == 0 ? n : gtk_side_pick(n + 1);
                GtkTextIter a, z;
                gtk_text_buffer_get_iter_at_offset(b, &a, at);
                if (what == 2 && gtk_side_pick(2)) {
                    gtk_text_buffer_get_iter_at_offset(b, &z, gtk_side_pick(n + 1));
                    gtk_text_buffer_select_range(b, &a, &z);
                } else {
                    gtk_text_buffer_place_cursor(b, &a);
                }
                g_string_append_printf(s, "cursor %d", at);
                break;
            }
            case 3:
            case 4:
            case 5: { /* typed */
                static const gchar* const TYPED[] = {"p", "r", "i", "n", "t", "P", ".", " ", "\n", "é", "x", "_", "pa"};
                GtkWidget* v = pick_view(t);
                if (v == NULL) break;
                const gchar* text = GTK_SIDE_SOME(TYPED);
                gtk_text_buffer_insert_at_cursor(gtk_text_view_get_buffer(GTK_TEXT_VIEW(v)), text, -1);
                g_string_append_printf(s, "typed [%s]", text);
                break;
            }
            case 6: { /* erased */
                GtkWidget* v = pick_view(t);
                if (v == NULL) break;
                GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(v));
                GtkTextIter at;
                gtk_text_buffer_get_iter_at_mark(b, &at, gtk_text_buffer_get_insert(b));
                gtk_text_buffer_backspace(b, &at, TRUE, TRUE);
                g_string_append(s, "backspace");
                break;
            }
            case 7:
            case 8:
            case 9:
            case 10: { /* a key */
                static const guint KEYS[] = {GDK_KEY_Tab, GDK_KEY_Tab, GDK_KEY_space, GDK_KEY_Up, GDK_KEY_Down,
                                             GDK_KEY_Page_Up, GDK_KEY_Page_Down, GDK_KEY_Return, GDK_KEY_KP_Enter,
                                             GDK_KEY_Escape, GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_Home, GDK_KEY_End,
                                             GDK_KEY_a, GDK_KEY_A, GDK_KEY_ISO_Left_Tab, GDK_KEY_Down};
                static const GdkModifierType MODS[] = {0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK,
                                                       GDK_CONTROL_MASK | GDK_SHIFT_MASK, GDK_ALT_MASK};
                guint kv = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                if (kv == GDK_KEY_space && gtk_side_pick(2)) mods = GDK_CONTROL_MASK;
                gboolean r = CALL(ipynb_complete_key)(t, kv, mods);
                g_string_append_printf(s, "key %s mods %d -> %d", gdk_keyval_name(kv), mods, r);
                break;
            }
            case 11:
            case 12:
            case 13:
                reply(t, s);
                break;
            case 14: { /* a row activated */
                Complete* c = t->complete;
                if (c == NULL || c->list == NULL) break;
                guint n = g_list_model_get_n_items(G_LIST_MODEL(c->shown));
                guint pos = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "activate %u", pos);
                if (n > 0) g_signal_emit_by_name(c->list, "activate", pos);
                break;
            }
            case 15:
                g_string_append(s, "hide");
                CALL(ipynb_complete_hide)(t);
                break;
            case 16:
                if (gtk_side_pick(3) != 0) break;
                g_string_append(s, "release");
                CALL(ipynb_complete_release)(t);
                break;
            case 17:
                if (gtk_side_pick(2) != 0) break;
                g_string_append(s, "cells built again");
                ipynb_side_build_cells(t);
                attach_all(t);
                break;
            case 20:
            case 21:
            case 22: { /* a code view asks */
                GtkWidget* v = code_view(t);
                if (v == NULL) break;
                gtk_widget_grab_focus(v);
                GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(v));
                GtkTextIter at;
                gint n = gtk_text_buffer_get_char_count(b);
                gtk_text_buffer_get_iter_at_offset(b, &at, gtk_side_pick(4) != 0 ? n : gtk_side_pick(n + 1));
                gtk_text_buffer_place_cursor(b, &at);
                gboolean tab = gtk_side_pick(2);
                gboolean r = CALL(ipynb_complete_key)(t, tab ? GDK_KEY_Tab : GDK_KEY_space, tab ? 0 : GDK_CONTROL_MASK);
                g_string_append_printf(s, "ask %s at %d -> %d; ", tab ? "Tab" : "Ctrl+Space",
                                       gtk_text_iter_get_offset(&at), r);
                if (gtk_side_pick(4) != 0) reply(t, s);
                break;
            }
            case 23: /* edits while waiting, always */
            case 24:
            case 25:
            case 26: { /* a session: ask, edit, answer, the keys of the list */
                GtkWidget* v = code_view(t);
                if (v == NULL) break;
                gtk_widget_grab_focus(v);
                GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(v));
                GtkTextIter at;
                gint n = gtk_text_buffer_get_char_count(b);
                gtk_text_buffer_get_iter_at_offset(b, &at, what == 23 && n > 2 ? gtk_side_pick(n - 1)
                                                            : gtk_side_pick(3) != 0 ? n : gtk_side_pick(n + 1));
                gtk_text_buffer_place_cursor(b, &at);
                if (what != 23 && gtk_side_pick(3) == 0) gtk_text_buffer_insert_at_cursor(b, gtk_side_pick(3) != 0 ? " " : "\n", -1);
                gboolean tab = gtk_side_pick(3) != 0;
                gboolean r = CALL(ipynb_complete_key)(t, tab ? GDK_KEY_Tab : GDK_KEY_space, tab ? 0 : GDK_CONTROL_MASK);
                g_string_append_printf(s, "session %s -> %d; ", tab ? "Tab" : "Ctrl+Space", r);
                for (gint e = what == 23 || gtk_side_pick(4) == 0 ? 1 + gtk_side_pick(2) : 0; e > 0; e--) edit(v, s);
                past_cursor = what == 23;
                reply_word(t, v, s);
                past_cursor = FALSE;
                gint keys = 1 + gtk_side_pick(4);
                for (gint k = keys; k > 0; k--) {
                    static const guint KEYS[] = {GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_Down, GDK_KEY_Page_Up,
                                                 GDK_KEY_Page_Down, GDK_KEY_Page_Down, GDK_KEY_Page_Up, GDK_KEY_Return,
                                                 GDK_KEY_KP_Enter, GDK_KEY_Tab, GDK_KEY_Escape, GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_Home,
                                                 GDK_KEY_End, GDK_KEY_ISO_Left_Tab, GDK_KEY_a, 0, 0};
                    guint kv = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    if (what == 23 && k == 1) kv = GDK_KEY_Return; /* the edits put in with the match */
                    if (what == 24 && k == keys) kv = GDK_KEY_Page_Down; /* past the first rows */
                    if (kv == 0) {
                        edit(v, s);
                        continue;
                    }
                    GdkModifierType mods = gtk_side_pick(5) == 0 ? GDK_SHIFT_MASK : gtk_side_pick(8) == 0 ? GDK_CONTROL_MASK : 0;
                    gboolean taken = CALL(ipynb_complete_key)(t, kv, mods);
                    Complete* c = t->complete;
                    g_string_append_printf(s, "key %s %d -> %d (visible %d focus %d selected %d); ", gdk_keyval_name(kv),
                                           mods, taken, c != NULL ? c->visible : -1, gtk_widget_has_focus(v),
                                           c != NULL && c->selection != NULL ? (gint)gtk_single_selection_get_selected(c->selection) : -2);
                }
                break;
            }
            default:
                g_string_append(s, "wait");
                break;
            }
            gtk_side_settle(win);
            g_string_append_c(s, '\n');
            state(t, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        CALL(ipynb_complete_release)(t);
        gtk_side_wait(NULL, 10);
        g_clear_pointer((IpynbKernel**)&t->kernel, ipynb_kernel_free);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        ipynb_side_tab_free(t);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_complete", run);
}
