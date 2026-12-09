/* Differential test of code_help: the C of HEAD (c_ prefix) and the Rust
 * port, side by side on the same random sequences.
 *
 * A tab (text view in an overlay container, an entry beside it to take the
 * focus) of a C, Python or text file with random text (calls, words,
 * punctuation), attached with or without a message callback. Fakes:
 * code_intel_hover() and code_intel_signature() (refused, or kept and
 * answered at a later step: Markdown with headings and fences, nothing;
 * signatures with or without a parameter range, overloads, docs),
 * code_intel_signature_triggers(), code_diag_at() (nothing or a problem)
 * and code_nav_find() (not code, or kept and answered: no match, a
 * declaration or definition with or without signature, documentation,
 * paths in or out of the root). Steps, mostly what follows a request:
 * help (keyboard), signature help, the answers, the cursor moved, text
 * typed (trigger characters, ")" before a ")" (often the inner one of
 * "))", so still in a call), words; typed fast) or deleted (these
 * steps end after the signature timer, so none fires in the next step
 * depending on how long it settles), keys (code_help_on_key: Escape,
 * modifiers, letters; often while a card shows), the mouse resting over the text (motion then the
 * 800 ms timer; or moved on, or left, before it), leaving, a click, a scroll, the
 * focus taken away, the mode (Emacs / Org: messages instead of cards), the
 * passive view, hide, detach / attach; help or signature help answered at
 * once (headings, the index's answer, a parameter up to the label's end). Compared after each step: the card
 * (visible, its text, where its tags start and end, its width request), the messages, the calls of the
 * fakes.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_hover -Wl,--wrap=code_intel_signature
 *   -Wl,--wrap=code_intel_signature_triggers -Wl,--wrap=code_diag_at -Wl,--wrap=code_nav_find"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_help.h"
#include "code/code_diag.h"
#include "code/code_index.h"
#include "code/code_intel.h"
#include "code/code_nav.h"
#include "code/lsp_protocol.h"
#include "gtk_side.h"

void c_code_help_attach(AppData* app, EditorTab* tab, CodeNavMessageFunc message);
void c_code_help_show(AppData* app, EditorTab* tab);
void c_code_help_signature(AppData* app, EditorTab* tab);
void c_code_help_on_key(EditorTab* tab, guint keyval);
void c_code_help_hide(EditorTab* tab);
void c_code_help_detach(EditorTab* tab);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean hover_on, signature_on, find_on;
static const gchar* triggers;
static const gchar* diag;
static CodeIntelTextFunc hover_func;
static gpointer hover_data;
static CodeIntelSignatureFunc sig_func;
static gpointer sig_data;
static CodeNavFoundFunc find_func;
static gpointer find_data;
static EditorTab* the_tab;

gboolean __wrap_code_intel_hover(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelTextFunc func,
                                 gpointer data);
gboolean __wrap_code_intel_hover(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelTextFunc func,
                                 gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[hover %d:%d: %d]", line, index, hover_on);
    if (!hover_on) return FALSE;
    hover_func = func;
    hover_data = data;
    return TRUE;
}

gboolean __wrap_code_intel_signature(AppData* app, EditorTab* tab, gint line, gint index,
                                     CodeIntelSignatureFunc func, gpointer data);
gboolean __wrap_code_intel_signature(AppData* app, EditorTab* tab, gint line, gint index,
                                     CodeIntelSignatureFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[signature %d:%d: %d]", line, index, signature_on);
    if (!signature_on) return FALSE;
    sig_func = func;
    sig_data = data;
    return TRUE;
}

const gchar* __wrap_code_intel_signature_triggers(AppData* app, EditorTab* tab);
const gchar* __wrap_code_intel_signature_triggers(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return triggers;
}

gchar* __wrap_code_diag_at(AppData* app, EditorTab* tab, gint line, gint index);
gchar* __wrap_code_diag_at(AppData* app, EditorTab* tab, gint line, gint index) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[diag %d:%d]", line, index);
    return g_strdup(diag);
}

gboolean __wrap_code_nav_find(AppData* app, EditorTab* tab, const gchar* name, CodeNavFoundFunc func, gpointer data);
gboolean __wrap_code_nav_find(AppData* app, EditorTab* tab, const gchar* name, CodeNavFoundFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[find %s: %d]", name, find_on);
    if (!find_on) return FALSE;
    find_func = func; /* a newer one replaces this one */
    find_data = data;
    return TRUE;
}

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(events, "[message %s: %s]", tab != NULL ? tab->name : "(null)", message);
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
    GtkTextIter a;
    gtk_text_buffer_get_iter_at_mark(w->tab->buffer, &a, gtk_text_buffer_get_insert(w->tab->buffer));
    g_string_append_printf(s, "cursor %d:%d focus %d pending hover %d signature %d find %d\n",
                           gtk_text_iter_get_line(&a), gtk_text_iter_get_line_offset(&a),
                           gtk_widget_has_focus(w->tab->view), hover_func != NULL, sig_func != NULL, find_func != NULL);
    GtkWidget* p = popover_of(w);
    if (p != NULL) {
        GtkWidget* text = find_type(p, GTK_TYPE_TEXT_VIEW);
        GtkWidget* scroll = find_type(p, GTK_TYPE_SCROLLED_WINDOW);
        gint wr = -2, hr = -2;
        if (scroll != NULL) gtk_widget_get_size_request(scroll, &wr, &hr);
        g_string_append_printf(s, "card visible %d width %d", gtk_widget_get_visible(p), wr);
        if (text != NULL) {
            GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(text));
            GtkTextIter x, y;
            gtk_text_buffer_get_bounds(b, &x, &y);
            gchar* t = gtk_text_buffer_get_text(b, &x, &y, TRUE);
            g_string_append_printf(s, " text '%s'", t);
            g_free(t);
            /* where the tags start and end (the bold parameter, headings...) */
            GtkTextIter it = x;
            g_string_append(s, " tags");
            while (gtk_text_iter_forward_to_tag_toggle(&it, NULL)) {
                GSList* on = gtk_text_iter_get_toggled_tags(&it, TRUE);
                GSList* off = gtk_text_iter_get_toggled_tags(&it, FALSE);
                g_string_append_printf(s, " %d+%u-%u", gtk_text_iter_get_offset(&it), g_slist_length(on), g_slist_length(off));
                g_slist_free(on);
                g_slist_free(off);
            }
        }
        g_string_append_c(s, '\n');
    }
    return g_string_free(s, FALSE);
}

static const gchar* const C_TEXTS[] = {
    "int add(int a, int b);\nint main(void) {\n    return add(1, foo(2, 3));\n}\n",
    "#define MAX 3\nstatic int count = MAX;\nprintf(\"%d\", count) ;\n",
    "x = y + z;\n\n  call(a,\n",
};
static const gchar* const PY_TEXTS[] = {"def run(self, x):\n    return self.helper(x, run(1))\n"};
static const gchar* const NAMES[] = {"main.c", "main.c", "tool.py", "notes.txt", "main.c", "lib.h"};
static const gchar* const TRIGGERS[] = {"", "(", "(,", "(,<"};
static const gchar* const DIAGS[] = {NULL, "**error**: expected `;`", "warning: unused"};
static const gchar* const MARKDOWNS[] = {
    NULL, "", "```c\nint add(int a, int b)\n```\n\nAdds.", "# Title\n## Sub\ntext\n```\n# not a heading\n```\n#tag",
    "\n\nplain   \n\n", "a very long line of documentation that goes on and on and on and on and on and on and on and on and on",
};
static const gchar* const LABELS[] = {"", "int add(int a, int b)", "run(self, x)", "f(<T> *p, [x])", "g()"};
static const gchar* const TYPED[] = {"(", ",", ")", "x", "<", " ", "a(", "\n"};
static const gchar* const DECLS[] = {"int add(int a, int b) {", "void run(void) {", "static int count = MAX;", "  def run(self, x):  ",
                                     "void f(char *p, int n);", ""};
static const gchar* const SIGS[] = {NULL, NULL, NULL, "(int a, int b)", "add(int a, int b)", "run(self, x) -> int"};
static const gchar* const DOCS[] = {NULL, "Adds two numbers.", "Uses *stars* and `ticks` <b>", "line\nline"};
static const gchar* const PATHS[] = {"/proj/src/a.c", "/proj/b.h", "/elsewhere/c.c", "/proj"};

static gboolean is_word_char(gunichar c, gpointer data) {
    (void)data;
    return g_unichar_isalnum(c) || c == '_' || c == '(' || c == ',';
}

static void move_cursor(EditorTab* tab, GString* s) {
    GtkTextIter it;
    gint lines = gtk_text_buffer_get_line_count(tab->buffer);
    gint line = gtk_side_pick(3) == 0 ? gtk_side_pick(lines) : -1;
    if (line < 0) gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    else gtk_text_buffer_get_iter_at_line(tab->buffer, &it, line);
    gint chars = gtk_text_iter_get_chars_in_line(&it);
    gtk_text_iter_set_line_offset(&it, chars > 0 ? gtk_side_pick(chars) : 0);
    if (gtk_side_pick(3) != 0 && !is_word_char(gtk_text_iter_get_char(&it), NULL)) {
        gtk_text_iter_forward_find_char(&it, is_word_char, NULL, NULL);
    }
    gtk_text_buffer_place_cursor(tab->buffer, &it);
    g_string_append_printf(s, "cursor %d", gtk_text_iter_get_offset(&it));
    gtk_side_wait(NULL, 170); /* the signature timer a move schedules */
}

/* The offset of a random letter (0 without any) */
static gint some_letter(EditorTab* tab) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(tab->buffer, &it);
    gint n = 0;
    do n += g_unichar_isalpha(gtk_text_iter_get_char(&it)); while (gtk_text_iter_forward_char(&it));
    if (n == 0) return 0;
    gint k = gtk_side_pick(n);
    gtk_text_buffer_get_start_iter(tab->buffer, &it);
    while (!(g_unichar_isalpha(gtk_text_iter_get_char(&it)) && k-- == 0)) gtk_text_iter_forward_char(&it);
    return gtk_text_iter_get_offset(&it);
}

/* The cursor on a random identifier */
static void move_to_word(EditorTab* tab, GString* s) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(tab->buffer, &it);
    gint n = 0;
    do n += g_unichar_isalpha(gtk_text_iter_get_char(&it)); while (gtk_text_iter_forward_char(&it));
    if (n == 0) return;
    gint k = gtk_side_pick(n);
    gtk_text_buffer_get_start_iter(tab->buffer, &it);
    while (!(g_unichar_isalpha(gtk_text_iter_get_char(&it)) && k-- == 0)) gtk_text_iter_forward_char(&it);
    gtk_text_buffer_place_cursor(tab->buffer, &it);
    g_string_append_printf(s, "on word %d", gtk_text_iter_get_offset(&it));
    gtk_side_wait(NULL, 170);
}

/* The cursor just after a random "(" or "," (inside a call, mostly) */
static void move_into_call(EditorTab* tab, GString* s) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(tab->buffer, &it);
    gint n = 0;
    do {
        gunichar c = gtk_text_iter_get_char(&it);
        if (c == '(' || c == ',') n++;
    } while (gtk_text_iter_forward_char(&it));
    if (n == 0) return;
    gint k = gtk_side_pick(n);
    gtk_text_buffer_get_start_iter(tab->buffer, &it);
    do {
        gunichar c = gtk_text_iter_get_char(&it);
        if ((c == '(' || c == ',') && k-- == 0) break;
    } while (gtk_text_iter_forward_char(&it));
    gtk_text_iter_forward_char(&it);
    if (gtk_side_pick(3) == 0) gtk_text_iter_forward_char(&it);
    gtk_text_buffer_place_cursor(tab->buffer, &it);
    g_string_append_printf(s, "into call %d; ", gtk_text_iter_get_offset(&it));
    gtk_side_wait(NULL, 170);
}

/* The point of the view over the character at the offset (or beyond its line) */
static void point_at(World* w, gint offset, gdouble* x, gdouble* y) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w->tab->buffer, &it, offset);
    GdkRectangle r;
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(w->tab->view), &it, &r);
    gint wx = 0, wy = 0;
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(w->tab->view), GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &wx, &wy);
    *x = wx + 2 + gtk_side_pick(3) * (gtk_side_pick(4) == 0 ? 60 : 1);
    *y = wy + r.height / 2.0;
}

static GtkEventController* controller(World* w, GType type) {
    GListModel* list = gtk_widget_observe_controllers(w->tab->view);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        /* The module's own: added last, listed first (the view's own come after) */
        if (found == NULL && G_TYPE_CHECK_INSTANCE_TYPE(c, type)) {
            found = c;
        } else {
            g_object_unref(c);
        }
    }
    g_object_unref(list);
    return found;
}

static void answer_find(World* w, GString* s) {
    CodeNavFoundFunc f = find_func;
    find_func = NULL;
    gint what = gtk_side_pick(4);
    CodeMatch* m = NULL;
    if (what != 0) {
        m = g_new0(CodeMatch, 1);
        m->path = g_strdup(gtk_side_pick(2) ? "/proj/src/a.c" : GTK_SIDE_SOME(PATHS)); /* under the root, mostly */
        m->symbol = g_new0(CodeSymbol, 1);
        m->symbol->name = g_strdup("add");
        m->symbol->kind = gtk_side_pick(8);
        m->symbol->declaration = gtk_side_pick(2);
        m->symbol->line = gtk_side_pick(40);
        m->symbol->text = g_strdup(GTK_SIDE_SOME(DECLS));
        m->symbol->signature = g_strdup(GTK_SIDE_SOME(SIGS));
    }
    const gchar* doc = GTK_SIDE_SOME(DOCS);
    const gchar* root = gtk_side_pick(4) == 0 ? NULL : "/proj";
    g_string_append_printf(s, "find answer %s doc %d root %d", m != NULL ? m->path : "(none)", doc != NULL, root != NULL);
    f(w->app, the_tab, m, doc, root, find_data);
    if (m != NULL) {
        g_free(m->symbol->name);
        g_free(m->symbol->text);
        g_free(m->symbol->signature);
        g_free(m->symbol);
        g_free(m->path);
        g_free(m);
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        EditorTab* tab = w.tab = the_tab = g_new0(EditorTab, 1);
        gint k = gtk_side_pick(G_N_ELEMENTS(NAMES));
        tab->name = g_strdup(NAMES[k]);
        tab->path = g_strdup_printf("/proj/%s", NAMES[k]);
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer,
                                 g_str_has_suffix(NAMES[k], ".py") ? GTK_SIDE_SOME(PY_TEXTS) : GTK_SIDE_SOME(C_TEXTS), -1);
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
        hover_on = gtk_side_pick(2) != 0;
        signature_on = gtk_side_pick(4) != 0;
        find_on = gtk_side_pick(5) != 0;
        triggers = GTK_SIDE_SOME(TRIGGERS);
        diag = GTK_SIDE_SOME(DIAGS);
        hover_func = NULL;
        sig_func = NULL;
        find_func = NULL;
        gboolean view_gone = FALSE;
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        gtk_widget_grab_focus(tab->view);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "%s: ", NAMES[k]);
        move_cursor(tab, s);
        g_string_append(s, "; ");
        g_string_truncate(events, 0);
        if (gtk_side_pick(10) != 0) {
            CALL(code_help_attach)(app, tab, gtk_side_pick(5) == 0 ? NULL : on_message);
            g_string_append(s, "attached; ");
        }
        gint steps = 6 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = view_gone ? 99 : gtk_side_pick(20);
            if (!view_gone && (hover_func != NULL || sig_func != NULL || find_func != NULL) && gtk_side_pick(2) == 0) {
                what = 5; /* mostly answered */
            } else if (!view_gone && popover_of(&w) != NULL && gtk_widget_get_visible(popover_of(&w)) && gtk_side_pick(3) == 0) {
                what = 9; /* a key over a card */
            }
            switch (what) {
            case 0: case 1:
                if (gtk_side_pick(4) != 0) { /* on a word, mostly */
                    move_to_word(tab, s);
                    g_string_append(s, "; ");
                }
                g_string_append(s, "help");
                CALL(code_help_show)(app, gtk_side_pick(20) == 0 ? NULL : tab);
                break;
            case 2: case 3:
                if (gtk_side_pick(3) != 0) move_into_call(tab, s);
                g_string_append(s, "signature");
                CALL(code_help_signature)(app, gtk_side_pick(20) == 0 ? NULL : tab);
                break;
            case 4:
                move_cursor(tab, s);
                break;
            case 5: {
                gint n = (hover_func != NULL) + (sig_func != NULL) + (find_func != NULL);
                if (n == 0) {
                    g_string_append(s, "nothing to answer");
                    break;
                }
                gint pick = gtk_side_pick(n);
                if (hover_func != NULL && pick-- == 0) {
                    CodeIntelTextFunc f = hover_func;
                    hover_func = NULL;
                    const gchar* md = GTK_SIDE_SOME(MARKDOWNS);
                    g_string_append_printf(s, "hover answer %d", md != NULL ? (gint)strlen(md) : -1);
                    f(app, tab, md, hover_data);
                } else if (sig_func != NULL && pick-- == 0) {
                    CodeIntelSignatureFunc f = sig_func;
                    sig_func = NULL;
                    LspSignature* sig = NULL;
                    if (gtk_side_pick(4) != 0) {
                        sig = g_new0(LspSignature, 1);
                        sig->label = g_strdup(GTK_SIDE_SOME(LABELS));
                        sig->documentation = gtk_side_pick(2) ? g_strdup("Adds *two* numbers.") : NULL;
                        gint len = (gint)strlen(sig->label);
                        sig->param_start = gtk_side_pick(4) == 0 ? -1 : gtk_side_pick(len + 2);
                        gint pe = gtk_side_pick(5);
                        sig->param_end = pe == 0 ? sig->param_start - 1 : pe == 1 ? len : sig->param_start + gtk_side_pick(6);
                        sig->count = gtk_side_pick(3);
                    }
                    g_string_append_printf(s, "signature answer %s", sig != NULL ? sig->label : "(none)");
                    f(app, tab, sig, sig_data);
                    if (sig != NULL) lsp_signature_free(sig);
                } else {
                    answer_find(&w, s);
                }
                break;
            }
            case 6: case 7: {
                const gchar* t = GTK_SIDE_SOME(TYPED);
                if (gtk_side_pick(3) == 0) { /* a ")" typed before one: still in the outer call */
                    GtkTextIter it;
                    gtk_text_buffer_get_start_iter(tab->buffer, &it);
                    gint n = 0;
                    do n += gtk_text_iter_get_char(&it) == ')'; while (gtk_text_iter_forward_char(&it));
                    if (n > 0) {
                        gint k = gtk_side_pick(n);
                        gtk_text_buffer_get_start_iter(tab->buffer, &it);
                        while (!(gtk_text_iter_get_char(&it) == ')' && k-- == 0)) gtk_text_iter_forward_char(&it);
                        if (gtk_side_pick(2) == 0) { /* mostly the inner one of "))": still in a call after */
                            GtkTextIter j;
                            gtk_text_buffer_get_start_iter(tab->buffer, &j);
                            do {
                                GtkTextIter nx = j;
                                if (gtk_text_iter_get_char(&j) == ')' && gtk_text_iter_forward_char(&nx)
                                    && gtk_text_iter_get_char(&nx) == ')') {
                                    it = j;
                                    break;
                                }
                            } while (gtk_text_iter_forward_char(&j));
                        }
                        gtk_text_buffer_place_cursor(tab->buffer, &it);
                        g_string_append_printf(s, "before ')' %d; ", gtk_text_iter_get_offset(&it));
                        gtk_side_wait(NULL, 170);
                        t = ")";
                    }
                }
                gtk_text_buffer_insert_at_cursor(tab->buffer, t, -1);
                gchar* e = g_strescape(t, NULL);
                g_string_append_printf(s, "type '%s'", e);
                g_free(e);
                if (gtk_side_pick(2) == 0) { /* typed fast: more before the timer */
                    const gchar* t2 = GTK_SIDE_SOME(TYPED);
                    gtk_text_buffer_insert_at_cursor(tab->buffer, t2, -1);
                    gchar* e2 = g_strescape(t2, NULL);
                    g_string_append_printf(s, " then '%s'", e2);
                    g_free(e2);
                }
                /* Each step ends after the module's timers: one left running would fire in the
                 * next step or not depending on how long that one settles */
                gtk_side_wait(w.win, 170);
                break;
            }
            case 8: {
                GtkTextIter it, prev;
                gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
                prev = it;
                if (gtk_text_iter_backward_char(&prev)) gtk_text_buffer_delete(tab->buffer, &prev, &it);
                g_string_append(s, "backspace");
                gtk_side_wait(w.win, 170); /* the signature timer (see above) */
                break;
            }
            case 9: {
                static const guint KEYS[] = {GDK_KEY_Escape, GDK_KEY_Shift_L, GDK_KEY_Control_R, GDK_KEY_a,
                                             GDK_KEY_Caps_Lock, GDK_KEY_Return, GDK_KEY_ISO_Level3_Shift};
                guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                g_string_append_printf(s, "key %s", gdk_keyval_name(key));
                CALL(code_help_on_key)(gtk_side_pick(20) == 0 ? NULL : tab, key);
                break;
            }
            case 10: case 11: {
                GtkEventController* motion = controller(&w, GTK_TYPE_EVENT_CONTROLLER_MOTION);
                if (motion == NULL) {
                    g_string_append(s, "no motion controller");
                    break;
                }
                gdouble x = 0, y = 0;
                point_at(&w, gtk_side_pick(3) != 0 ? some_letter(tab) : gtk_side_pick(gtk_text_buffer_get_char_count(tab->buffer) + 1),
                         &x, &y); /* over a word, mostly */
                g_signal_emit_by_name(motion, "motion", x, y);
                g_string_append_printf(s, "motion %.0f,%.0f", x, y);
                if (gtk_side_pick(3) != 0) {
                    gtk_side_wait(w.win, 850); /* the hover timer */
                    g_string_append(s, " rested");
                } else { /* moved on before the timer: left the view, or rested further on */
                    if (gtk_side_pick(2)) {
                        g_signal_emit_by_name(motion, "leave");
                        g_string_append(s, " then left");
                    } else {
                        point_at(&w, gtk_side_pick(gtk_text_buffer_get_char_count(tab->buffer) + 1), &x, &y);
                        g_signal_emit_by_name(motion, "motion", x, y);
                        g_string_append_printf(s, " then %.0f,%.0f", x, y);
                    }
                    gtk_side_wait(w.win, 850);
                }
                g_object_unref(motion);
                break;
            }
            case 12: {
                gint k2 = gtk_side_pick(3);
                GType types[] = {GTK_TYPE_EVENT_CONTROLLER_MOTION, GTK_TYPE_GESTURE_CLICK, GTK_TYPE_EVENT_CONTROLLER_SCROLL};
                GtkEventController* c = controller(&w, types[k2]);
                if (c == NULL) {
                    g_string_append(s, "no controller");
                    break;
                }
                if (k2 == 0) {
                    g_signal_emit_by_name(c, "leave");
                    g_string_append(s, "leave");
                } else if (k2 == 1) {
                    g_signal_emit_by_name(c, "pressed", 1, 5.0, 5.0);
                    g_string_append(s, "press");
                } else {
                    gboolean ret = FALSE;
                    g_signal_emit_by_name(c, "scroll", 0.0, 1.0, &ret);
                    g_string_append_printf(s, "scroll %d", ret);
                }
                g_object_unref(c);
                break;
            }
            case 13:
                if (gtk_side_pick(2)) {
                    gtk_widget_grab_focus(w.entry);
                    g_string_append(s, "focus away");
                } else {
                    gtk_widget_grab_focus(tab->view);
                    g_string_append(s, "focus back");
                }
                break;
            case 14: {
                gint k2 = gtk_side_pick(6);
                if (k2 == 0) {
                    tab->view_passive = !tab->view_passive;
                    g_string_append_printf(s, "passive %d", tab->view_passive);
                } else if (k2 == 1) {
                    tab->mode = (EditorMode)gtk_side_pick(4);
                    g_string_append_printf(s, "mode %d", tab->mode);
                } else if (k2 == 2) {
                    diag = GTK_SIDE_SOME(DIAGS);
                    g_string_append_printf(s, "diag %s", diag != NULL ? diag : "(none)");
                } else {
                    hover_on = gtk_side_pick(2) != 0;
                    signature_on = gtk_side_pick(4) != 0;
                    find_on = gtk_side_pick(5) != 0;
                    triggers = GTK_SIDE_SOME(TRIGGERS);
                    g_string_append_printf(s, "server %d %d %d '%s'", hover_on, signature_on, find_on, triggers);
                }
                break;
            }
            case 15:
                g_string_append(s, "hide");
                CALL(code_help_hide)(gtk_side_pick(10) == 0 ? NULL : tab);
                break;
            case 16:
                if (i >= steps - 3 && gtk_side_pick(3) == 0) { /* the last steps only */
                    g_string_append(s, "view destroyed");
                    gtk_side_set_state(NULL, NULL); /* the view is gone: no state of it */
                    gtk_overlay_set_child(GTK_OVERLAY(tab->container), NULL);
                    view_gone = TRUE;
                } else if (gtk_side_pick(2)) {
                    g_string_append(s, "detach");
                    CALL(code_help_detach)(gtk_side_pick(10) == 0 ? NULL : tab);
                } else {
                    g_string_append(s, "attach");
                    CALL(code_help_attach)(app, tab, on_message);
                }
                break;
            case 17: { /* help on a word answered at once: a hover with headings, or none and the index */
                move_to_word(tab, s);
                g_string_append(s, "; help");
                CALL(code_help_show)(app, tab);
                if (hover_func != NULL) {
                    static const gchar* const HEADED[] = {"# Title\ntext", "## Sub  \n```\n# kept\n```\n#tag", NULL};
                    CodeIntelTextFunc f = hover_func;
                    hover_func = NULL;
                    const gchar* md = GTK_SIDE_SOME(HEADED);
                    g_string_append_printf(s, ", hover %s", md != NULL ? "headings" : "none");
                    f(app, tab, md, hover_data);
                }
                if (find_func != NULL) {
                    g_string_append(s, ", ");
                    answer_find(&w, s);
                }
                break;
            }
            case 18: { /* signature help answered at once, the parameter up to the label's end or not */
                move_into_call(tab, s);
                g_string_append(s, "signature");
                CALL(code_help_signature)(app, tab);
                if (sig_func != NULL) {
                    CodeIntelSignatureFunc f = sig_func;
                    sig_func = NULL;
                    LspSignature* sig = g_new0(LspSignature, 1);
                    sig->label = g_strdup("int add(int a, int b)");
                    sig->param_start = 15;
                    sig->param_end = 20 + gtk_side_pick(3); /* 21: the end */
                    sig->count = 1;
                    g_string_append_printf(s, ", answer %d-%d", sig->param_start, sig->param_end);
                    f(app, tab, sig, sig_data);
                    lsp_signature_free(sig);
                }
                break;
            }
            default:
                g_string_append(s, "idle");
                gtk_side_wait(w.win, 40);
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
        /* Pending answers are dropped with the tab (as code_intel and code_nav do) */
        hover_func = NULL;
        sig_func = NULL;
        find_func = NULL;
        if (!view_gone) CALL(code_help_detach)(tab);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_list_free(app->editors);
        app->editors = NULL;
        /* tab and app are kept: a timer or the view's data may still read them */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_help", run);
}
