/* Differential test of code_complete: the C of HEAD (c_ prefix) and the
 * Rust port, side by side on the same random sequences.
 *
 * A tab (text view in an overlay container, an entry beside it to take the
 * focus) of a C, Python or text file with random text; attached with or
 * without a can_auto predicate. The language server is a fake:
 * code_intel_completion() (refused, or kept and answered at a later step
 * with no list, an empty one or random items: labels, details, docs,
 * insert / filter / sort texts, kinds, text edits around the request's
 * word or elsewhere, their columns snapped to character starts: GTK
 * aborts on a column inside a character, in C as in Rust; incomplete; or
 * one item replacing the word, accepted at once) and code_intel_cancel() / code_intel_completion_triggers()
 * wrapped; the buffer identifiers fallback is real. Steps, mostly what
 * follows a popup: typing (word characters, a trigger character,
 * newlines, several characters; typed fast, or a word erased in part
 * before its timer; every typing step ends after the timers, so none
 * fires in the next step depending on how long it settles), a backspace, the
 * cursor moved (same line or not), Ctrl+Space, an answer, the keys of
 * code_complete_handle_key() (Escape, Tab, Return, arrows, Ctrl+N/P,
 * pages, others), a row activated, the focus taken away, a click, the
 * predicate or the passive view or the Org mode switched, hide, detach
 * (the end of the round: editor_view_release() detaches a view about to
 * go, and a key after it reaches the freed list in C as in Rust), attach
 * again. Compared after each step: the buffer and cursor, the
 * popover (visible, its widget tree with the rows and the documentation,
 * the selected row), the focus, the calls of the fakes.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_completion -Wl,--wrap=code_intel_cancel
 *   -Wl,--wrap=code_intel_completion_triggers"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_complete.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "gtk_side.h"

void c_code_complete_attach(AppData* app, EditorTab* tab, CodeCompleteCanAutoFunc can_auto);
void c_code_complete_detach(EditorTab* tab);
void c_code_complete_trigger(AppData* app, EditorTab* tab);
void c_code_complete_hide(EditorTab* tab);
gboolean c_code_complete_handle_key(EditorTab* tab, guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean completion_on;
static const gchar* triggers;
static gboolean can_auto_value;
static CodeIntelCompletionFunc pending_func;
static gpointer pending_data;
static EditorTab* pending_tab;
static gint64 next_id;
static gint req_line, req_index; /* of the latest request */

gint64 __wrap_code_intel_completion(AppData* app, EditorTab* tab, gint line, gint index, const gchar* trigger_char,
                                    CodeIntelCompletionFunc func, gpointer data);
gint64 __wrap_code_intel_completion(AppData* app, EditorTab* tab, gint line, gint index, const gchar* trigger_char,
                                    CodeIntelCompletionFunc func, gpointer data) {
    (void)app;
    g_string_append_printf(events, "[completion %d:%d trigger %s: %d]", line, index,
                           trigger_char != NULL ? trigger_char : "(null)", completion_on);
    if (!completion_on) return 0;
    /* An older request is not answered any more (its data leaks, as when
     * code_intel drops it) */
    pending_func = func;
    pending_data = data;
    pending_tab = tab;
    req_line = line;
    req_index = index;
    return ++next_id;
}

void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id);
void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[cancel %s]", req_id == next_id ? "last" : "older");
    if (req_id == next_id && gtk_side_pick(3) == 0) pending_func = NULL; /* else it answers all the same */
}

const gchar* __wrap_code_intel_completion_triggers(AppData* app, EditorTab* tab);
const gchar* __wrap_code_intel_completion_triggers(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return triggers;
}

static gboolean can_auto(EditorTab* tab) {
    (void)tab;
    return can_auto_value;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* entry;
    AppData* app;
    EditorTab* tab;
} World;

static GtkWidget* popover_of(World* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->tab->container); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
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

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(w->tab->buffer, &a, &b);
    gchar* text = gtk_text_buffer_get_text(w->tab->buffer, &a, &b, TRUE);
    gtk_text_buffer_get_iter_at_mark(w->tab->buffer, &a, gtk_text_buffer_get_insert(w->tab->buffer));
    g_string_append_printf(s, "text '%s' cursor %d:%d focus %d pending %d\n", text, gtk_text_iter_get_line(&a),
                           gtk_text_iter_get_line_offset(&a), gtk_widget_has_focus(w->tab->view), pending_func != NULL);
    g_free(text);
    GtkWidget* p = popover_of(w);
    if (p != NULL) {
        GtkWidget* list = find_type(p, GTK_TYPE_LIST_VIEW);
        GtkSelectionModel* model = list != NULL ? gtk_list_view_get_model(GTK_LIST_VIEW(list)) : NULL;
        g_string_append_printf(s, "popover visible %d items %u selected %d\n", gtk_widget_get_visible(p),
                               model != NULL ? g_list_model_get_n_items(G_LIST_MODEL(model)) : 0,
                               model != NULL ? (gint)gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)) : -2);
        if (gtk_widget_get_visible(p)) {
            gchar* dump = widget_dump(p);
            g_string_append(s, dump);
            g_free(dump);
        }
    }
    return g_string_free(s, FALSE);
}

static const gchar* const TEXTS[] = {
    "int counter = 0;\nint count_all(void);\nstruct node* n;\nco",
    "def compute(x):\n    return comp\n",
    "alpha alphabet Alpine al\nbeta\n",
    "",
    "int counter = 0;\nint count_all(void);\nstruct node* n;\nco",
};
static const gchar* const NAMES[] = {"main.c", "main.c", "tool.py", "notes.txt", "main.c", "lib.h"};
static const gchar* const TRIGGERS[] = {NULL, ".", ".>:"};
static const gchar* const TYPED[] = {"c", "o", "u", "n", "t", "a", "l", "_", ".", ">", "\n", "xy", " ", "é", "(", "count", "co", "total", "ou", "x = y"};
static const gchar* const LABELS[] = {"count", "counter", "count_all", "Counter", "recount", "alpha", "x",
                                      "<b>bold</b>", "concat", "co"};
static const gchar* const DOCS[] = {NULL, "", "Counts.", "Line one\nline two\r\nthree", "   ", "<i>doc</i>"};

static LspCompletionItem* some_item(void) {
    LspCompletionItem* it = g_new0(LspCompletionItem, 1);
    it->label = g_strdup(GTK_SIDE_SOME(LABELS));
    it->detail = gtk_side_pick(3) == 0 ? g_strdup(gtk_side_pick(2) ? "int (void)" : "<T> & x") : gtk_side_pick(2) ? g_strdup("") : NULL;
    it->documentation = g_strdup(GTK_SIDE_SOME(DOCS));
    it->insert_text = gtk_side_pick(3) == 0 ? g_strdup(gtk_side_pick(2) ? "inserted()" : "") : NULL;
    it->filter_text = gtk_side_pick(4) == 0 ? g_strdup(GTK_SIDE_SOME(LABELS)) : NULL;
    it->sort_text = gtk_side_pick(3) == 0 ? g_strdup_printf("%02d", gtk_side_pick(20)) : NULL;
    it->kind = gtk_side_pick(16);
    if (gtk_side_pick(3) == 0) {
        it->has_edit = gtk_side_pick(5) != 0;
        if (gtk_side_pick(2)) { /* the word of the request, as servers do */
            it->edit_start_line = it->edit_end_line = req_line;
            it->edit_end_col = MAX(req_index + gtk_side_pick(3) - 1, 0); /* before, at or after the cursor */
            it->edit_start_col = MAX(req_index - 1 - gtk_side_pick(4), 0);
        } else {
            it->edit_start_line = gtk_side_pick(5) - 1;
            it->edit_start_col = gtk_side_pick(6) - 1;
            it->edit_end_line = gtk_side_pick(3) == 0 ? it->edit_start_line + 1 : it->edit_start_line;
            it->edit_end_col = it->edit_start_col + gtk_side_pick(8);
        }
        it->edit_text = gtk_side_pick(6) == 0 ? NULL : g_strdup(gtk_side_pick(2) ? "edited" : "two\nlines");
    }
    return it;
}

/* A byte column of a line moved back to a character start: a column inside
 * a character aborts GTK, in C as in Rust (the server's columns are trusted) */
static gint snap_column(GtkTextBuffer* buf, gint line, gint col) {
    if (line < 0 || line >= gtk_text_buffer_get_line_count(buf) || col <= 0) return col;
    GtkTextIter s, e;
    gtk_text_buffer_get_iter_at_line(buf, &s, line);
    e = s;
    if (!gtk_text_iter_ends_line(&e)) gtk_text_iter_forward_to_line_end(&e);
    gchar* text = gtk_text_iter_get_slice(&s, &e);
    gint n = (gint)strlen(text);
    while (col > 0 && col < n && (text[col] & 0xC0) == 0x80) col--;
    g_free(text);
    return col;
}

static void snap_edits(GtkTextBuffer* buf, LspCompletionList* list) {
    for (guint i = 0; list != NULL && list->items != NULL && i < list->items->len; i++) {
        LspCompletionItem* it = g_ptr_array_index(list->items, i);
        if (!it->has_edit) continue;
        it->edit_start_col = snap_column(buf, it->edit_start_line, it->edit_start_col);
        it->edit_end_col = snap_column(buf, it->edit_end_line, it->edit_end_col);
    }
}

static gboolean is_word_char(gunichar c, gpointer data) {
    (void)data;
    return g_unichar_isalnum(c) || c == '_';
}

static void move_cursor(EditorTab* tab, GString* s) {
    GtkTextIter it;
    gint lines = gtk_text_buffer_get_line_count(tab->buffer);
    if (gtk_side_pick(2) == 0) { /* on its line */
        gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
        gint chars = gtk_text_iter_get_chars_in_line(&it);
        gtk_text_iter_set_line_offset(&it, chars > 0 ? gtk_side_pick(chars) : 0);
    } else {
        gtk_text_buffer_get_iter_at_line(tab->buffer, &it, gtk_side_pick(lines));
        if (!gtk_text_iter_ends_line(&it)) gtk_text_iter_forward_to_line_end(&it);
        if (gtk_side_pick(3) == 0) gtk_text_iter_backward_find_char(&it, is_word_char, NULL, NULL);
    }
    gtk_text_buffer_place_cursor(tab->buffer, &it);
    g_string_append_printf(s, "cursor %d", gtk_text_iter_get_offset(&it));
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        EditorTab* tab = w.tab = g_new0(EditorTab, 1);
        const gchar* name = GTK_SIDE_SOME(NAMES);
        tab->name = g_strdup(name);
        tab->path = gtk_side_pick(10) == 0 ? NULL : g_strdup_printf("/p/%s", name);
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer, GTK_SIDE_SOME(TEXTS), -1);
        GtkTextIter end;
        gtk_text_buffer_get_end_iter(tab->buffer, &end);
        gtk_text_buffer_place_cursor(tab->buffer, &end);
        tab->view = gtk_text_view_new_with_buffer(tab->buffer);
        gtk_widget_set_vexpand(tab->view, TRUE);
        tab->container = gtk_overlay_new();
        gtk_overlay_set_child(GTK_OVERLAY(tab->container), tab->view);
        app->editors = g_list_append(NULL, tab);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        w.entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.entry);
        gtk_box_append(GTK_BOX(box), tab->container);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 700, 500);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_present(GTK_WINDOW(w.win));
        completion_on = gtk_side_pick(3) != 0;
        triggers = GTK_SIDE_SOME(TRIGGERS);
        can_auto_value = gtk_side_pick(6) != 0;
        pending_func = NULL;
        gboolean view_gone = FALSE;
        /* After a detach only the view's end comes (editor_view_release()):
         * a key would reach the freed list, in C as in Rust */
        gboolean detached = FALSE;
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        gtk_widget_grab_focus(tab->view);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "%s path %d: ", name, tab->path != NULL);
        g_string_truncate(events, 0);
        if (gtk_side_pick(10) != 0) {
            CALL(code_complete_attach)(app, tab, gtk_side_pick(4) == 0 ? NULL : can_auto);
            g_string_append(s, "attached; ");
        }
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            GtkWidget* p = popover_of(&w);
            gboolean shown = p != NULL && gtk_widget_get_visible(p);
            gint what = view_gone || detached ? 99 : gtk_side_pick(16);
            if (!view_gone && !detached && pending_func != NULL && gtk_side_pick(2) == 0) what = 6; /* mostly answered */
            else if (!view_gone && !detached && shown && gtk_side_pick(2) == 0) { /* keys mostly, typing, the cursor moved */
                gint k = gtk_side_pick(6);
                what = k == 0 ? 0 : k == 1 ? 4 : 7;
            }
            else if (!view_gone && !detached && !shown && pending_func == NULL && gtk_side_pick(3) == 0) {
                what = gtk_side_pick(3) == 0 ? 5 : 0; /* a new request: Ctrl+Space or a word typed */
            }
            if (what == 6 && pending_func == NULL) what = 0;
            switch (what) {
            case 0: case 1: case 2: {
                const gchar* t = GTK_SIDE_SOME(TYPED);
                gtk_text_buffer_insert_at_cursor(tab->buffer, t, -1);
                gchar* shown_t = g_strescape(t, NULL);
                g_string_append_printf(s, "type '%s'", shown_t);
                g_free(shown_t);
                /* Each step ends after the module's timers: one left running would fire in the
                 * next step or not depending on how long that one settles */
                if (gtk_side_pick(3) != 0) {
                    gtk_side_wait(w.win, 200); /* the timers */
                    g_string_append(s, " waited");
                } else if (gtk_side_pick(2) == 0) { /* typed fast: more before the timer */
                    const gchar* t2 = GTK_SIDE_SOME(TYPED);
                    gtk_text_buffer_insert_at_cursor(tab->buffer, t2, -1);
                    gchar* e2 = g_strescape(t2, NULL);
                    g_string_append_printf(s, " then '%s', waited", e2);
                    g_free(e2);
                    gtk_side_wait(w.win, 200);
                } else { /* a word typed, erased in part before the timer */
                    if (gtk_side_pick(2)) completion_on = FALSE;
                    gtk_text_buffer_insert_at_cursor(tab->buffer, "co", -1);
                    GtkTextIter it, prev;
                    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
                    prev = it;
                    if (gtk_text_iter_backward_char(&prev)) gtk_text_buffer_delete(tab->buffer, &prev, &it);
                    gtk_side_wait(w.win, 200);
                    g_string_append_printf(s, " 'co' erased, waited (server %d)", completion_on);
                }
                break;
            }
            case 3: {
                GtkTextIter it, prev;
                gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
                prev = it;
                if (gtk_text_iter_backward_char(&prev)) gtk_text_buffer_delete(tab->buffer, &prev, &it);
                g_string_append(s, "backspace");
                gtk_side_wait(w.win, 200); /* the timers (see above) */
                break;
            }
            case 4:
                move_cursor(tab, s);
                break;
            case 5:
                g_string_append(s, "trigger");
                CALL(code_complete_trigger)(app, gtk_side_pick(20) == 0 ? NULL : tab);
                break;
            case 6: {
                CodeIntelCompletionFunc f = pending_func;
                pending_func = NULL;
                if (gtk_side_pick(4) == 0 && g_list_find(app->editors, pending_tab) != NULL) {
                    /* One item replacing the word of the request (its end before, at or after the
                     * cursor), filtered on the word at the cursor, then accepted */
                    GtkTextIter cur, ws;
                    gtk_text_buffer_get_iter_at_mark(tab->buffer, &cur, gtk_text_buffer_get_insert(tab->buffer));
                    ws = cur;
                    while (!gtk_text_iter_starts_line(&ws)) {
                        GtkTextIter b = ws;
                        gtk_text_iter_backward_char(&b);
                        if (!is_word_char(gtk_text_iter_get_char(&b), NULL)) break;
                        ws = b;
                    }
                    LspCompletionList* one = g_new0(LspCompletionList, 1);
                    one->items = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_completion_item_free);
                    LspCompletionItem* it = g_new0(LspCompletionItem, 1);
                    it->label = g_strdup("edited_item");
                    it->filter_text = gtk_text_iter_get_slice(&ws, &cur);
                    it->has_edit = TRUE;
                    it->edit_start_line = it->edit_end_line = req_line;
                    it->edit_start_col = MAX(req_index - 1 - gtk_side_pick(3), 0);
                    it->edit_end_col = MAX(req_index + gtk_side_pick(3) - 1, 0);
                    it->edit_text = g_strdup("edited");
                    g_ptr_array_add(one->items, it);
                    snap_edits(tab->buffer, one);
                    g_string_append_printf(s, "edit answer %d-%d '%s'", it->edit_start_col, it->edit_end_col,
                                           it->filter_text);
                    f(app, pending_tab, one, pending_data);
                    lsp_completion_list_free(one);
                    gboolean handled = CALL(code_complete_handle_key)(tab, GDK_KEY_Tab, 0);
                    g_string_append_printf(s, "; Tab: %d", handled);
                    break;
                }
                LspCompletionList* list = NULL;
                gint kind = gtk_side_pick(10); /* 3 and more: items */
                if (kind > 0) {
                    list = g_new0(LspCompletionList, 1);
                    list->incomplete = gtk_side_pick(2) == 0;
                    if (kind > 1) {
                        list->items = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_completion_item_free);
                        gint n = kind == 2 ? 0 : 1 + gtk_side_pick(gtk_side_pick(3) == 0 ? 70 : 9);
                        for (gint k = 0; k < n; k++) g_ptr_array_add(list->items, some_item());
                    }
                }
                g_string_append_printf(s, "answer %d items %d incomplete %d", kind,
                                       list != NULL && list->items != NULL ? (gint)list->items->len : -1,
                                       list != NULL && list->incomplete);
                snap_edits(tab->buffer, list);
                if (g_list_find(app->editors, pending_tab) != NULL) f(app, pending_tab, list, pending_data);
                else g_string_append(s, " dropped");
                if (list != NULL) lsp_completion_list_free(list);
                break;
            }
            case 7: case 8: {
                GtkWidget* nav_list = shown && p != NULL ? find_type(p, GTK_TYPE_LIST_VIEW) : NULL;
                if (nav_list != NULL && gtk_side_pick(3) == 0) {
                    /* Down once per row (around, back to the start), then a page down */
                    GListModel* m = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(nav_list)));
                    guint n = g_list_model_get_n_items(m);
                    gint handled = 0;
                    for (guint t = 0; t < n; t++) handled += CALL(code_complete_handle_key)(tab, GDK_KEY_Down, 0);
                    handled += CALL(code_complete_handle_key)(tab, GDK_KEY_Page_Down, 0);
                    g_string_append_printf(s, "Down x%u, Page_Down: %d handled", n, handled);
                    break;
                }
                static const guint KEYS[] = {GDK_KEY_Escape, GDK_KEY_Tab, GDK_KEY_ISO_Left_Tab, GDK_KEY_Return,
                                             GDK_KEY_KP_Enter, GDK_KEY_Down, GDK_KEY_Up, GDK_KEY_n, GDK_KEY_N,
                                             GDK_KEY_p, GDK_KEY_P, GDK_KEY_Page_Down, GDK_KEY_Page_Up, GDK_KEY_a,
                                             GDK_KEY_Down, GDK_KEY_Up};
                static const guint ACCEPT[] = {GDK_KEY_Tab, GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_ISO_Left_Tab};
                gint kind = gtk_side_pick(3);
                static const guint MOVES[] = {GDK_KEY_Down, GDK_KEY_Up, GDK_KEY_Page_Down, GDK_KEY_Page_Up, GDK_KEY_Down};
                guint k = kind == 0 ? MOVES[gtk_side_pick(G_N_ELEMENTS(MOVES))]
                          : kind == 1 ? ACCEPT[gtk_side_pick(G_N_ELEMENTS(ACCEPT))]
                                      : KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = gtk_side_pick(3) == 0 ? GDK_CONTROL_MASK : 0;
                gint times = 1 + (kind == 0 ? gtk_side_pick(7) : gtk_side_pick(2) ? gtk_side_pick(4) : 0); /* the arrows wrap */
                for (gint t = 0; t < times; t++) {
                    gboolean handled = CALL(code_complete_handle_key)(gtk_side_pick(20) == 0 ? NULL : tab, k, mods);
                    g_string_append_printf(s, "key %s %u: %d; ", gdk_keyval_name(k), mods, handled);
                }
                break;
            }
            case 9: {
                GtkWidget* list = p != NULL ? find_type(p, GTK_TYPE_LIST_VIEW) : NULL;
                if (list == NULL || !shown) {
                    g_string_append(s, "no list");
                    break;
                }
                guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
                guint pos = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "activate %u of %u", pos, n);
                if (n > 0) g_signal_emit_by_name(list, "activate", pos);
                break;
            }
            case 10:
                if (gtk_widget_has_focus(tab->view) && gtk_side_pick(3) == 0) {
                    gtk_widget_grab_focus(w.entry);
                    g_string_append(s, "focus away");
                } else {
                    gtk_widget_grab_focus(tab->view);
                    g_string_append(s, "focus back");
                }
                break;
            case 11: {
                GListModel* ctls = gtk_widget_observe_controllers(tab->view);
                for (guint c = 0; c < g_list_model_get_n_items(ctls); c++) {
                    GtkEventController* ctl = g_list_model_get_item(ctls, c);
                    if (GTK_IS_GESTURE_CLICK(ctl) && gtk_event_controller_get_propagation_phase(ctl) == GTK_PHASE_CAPTURE) {
                        g_signal_emit_by_name(ctl, "pressed", 1, 10.0, 10.0);
                    }
                    g_object_unref(ctl);
                }
                g_object_unref(ctls);
                g_string_append(s, "click");
                break;
            }
            case 12: {
                gint k = gtk_side_pick(5);
                if (k == 0) {
                    can_auto_value = !can_auto_value;
                    g_string_append_printf(s, "can auto %d", can_auto_value);
                } else if (k == 1) {
                    tab->view_passive = !tab->view_passive;
                    g_string_append_printf(s, "passive %d", tab->view_passive);
                } else if (k == 2) {
                    tab->mode = tab->mode == EDITOR_MODE_ORGMODE ? EDITOR_MODE_NOTEPAD : EDITOR_MODE_ORGMODE;
                    g_string_append_printf(s, "org %d", tab->mode == EDITOR_MODE_ORGMODE);
                } else {
                    completion_on = gtk_side_pick(3) != 0;
                    triggers = GTK_SIDE_SOME(TRIGGERS);
                    g_string_append_printf(s, "server %d '%s'", completion_on, triggers != NULL ? triggers : "(null)");
                }
                break;
            }
            case 13:
                g_string_append(s, "hide");
                CALL(code_complete_hide)(gtk_side_pick(10) == 0 ? NULL : tab);
                break;
            case 14:
                if (i >= steps - 3 && gtk_side_pick(3) == 0) { /* last steps only */
                    g_string_append(s, "view destroyed");
                    gtk_overlay_set_child(GTK_OVERLAY(tab->container), NULL);
                    view_gone = TRUE;
                } else if (gtk_side_pick(2) && i >= steps - 3) { /* the end of the round too */
                    g_string_append(s, "detach");
                    gboolean really = gtk_side_pick(10) != 0;
                    CALL(code_complete_detach)(really ? tab : NULL);
                    detached = really;
                } else {
                    g_string_append(s, "attach");
                    CALL(code_complete_attach)(app, tab, can_auto);
                }
                break;
            default:
                g_string_append(s, "idle");
                gtk_side_wait(w.win, 60);
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            if (!view_gone) {
                gchar* state = state_of(&w);
                g_string_append(s, state);
                g_free(state);
            }
            g_string_append_printf(s, "events %s\n", events->str);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        /* Pending answers are dropped with the tab (their data leaks, as in code_intel) */
        pending_func = NULL;
        if (!view_gone) CALL(code_complete_detach)(tab);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_list_free(app->editors);
        app->editors = NULL;
        /* tab and app are kept: a timer or the view's data may still read them */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_complete", run);
}
