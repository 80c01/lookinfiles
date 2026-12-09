/* Differential test of code_actions: the C of HEAD (c_ prefix) and the
 * Rust port, side by side on the same random sequences.
 *
 * A tab (text view in an overlay container) with random text (spaces or
 * tabs), cursor and selection; the language server is a fake:
 * code_intel_supports() (format, range format, code actions: any mix),
 * code_intel_format() and code_intel_code_actions() (refused, or kept and
 * answered at a later step: a failure, nothing, random edits / actions
 * with titles, kinds, preferred, disabled, an edit, a command or neither),
 * code_intel_resolve_action() (refused, or kept: no change, an edit, a
 * command) and code_intel_execute_command() wrapped, as is
 * code_edits_apply() (its done called at once, some files failed); the
 * edits of a format go through the real code_edits_apply_buffer(). Steps
 * (mostly the next one of what is running):
 * format (whole file or selection), show the actions, an answer, an item
 * clicked, a number key (keypad, modifiers), the popover closed, the tab
 * closed or reopened, the cursor or selection moved, the text changed,
 * code_actions_indent_spaces(). Compared after each step: the popover's
 * widget tree, the buffer and the cursor, the focus, the calls of the
 * fakes and the messages.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_supports -Wl,--wrap=code_intel_format
 *   -Wl,--wrap=code_intel_code_actions -Wl,--wrap=code_intel_resolve_action
 *   -Wl,--wrap=code_intel_execute_command -Wl,--wrap=code_edits_apply"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_actions.h"
#include "code/code_edits.h"
#include "code/code_intel.h"
#include "code/lsp_actions.h"
#include "code/lsp_protocol.h"
#include "gtk_side.h"

gboolean c_code_actions_indent_spaces(GtkTextBuffer* buffer, gint* size);
void c_code_actions_format(AppData* app, EditorTab* tab, gboolean whole, CodeNavMessageFunc message);
void c_code_actions_show(AppData* app, EditorTab* tab, CodeNavMessageFunc message);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static guint supports_mask; /* 1 format, 2 range, 4 actions */
static gboolean format_on, actions_on, resolve_on, execute_on;

static CodeIntelEditsFunc format_func;
static gpointer format_data;
static CodeIntelActionsFunc actions_func;
static gpointer actions_data;
static CodeIntelActionFunc resolve_func;
static gpointer resolve_data;

gboolean __wrap_code_intel_supports(AppData* app, EditorTab* tab, CodeIntelFeature feature);
gboolean __wrap_code_intel_supports(AppData* app, EditorTab* tab, CodeIntelFeature feature) {
    (void)app;
    (void)tab;
    gboolean r = (supports_mask & (1u << feature)) != 0;
    g_string_append_printf(events, "[supports %d: %d]", feature, r);
    return r;
}

gboolean __wrap_code_intel_format(AppData* app, EditorTab* tab, gint sl, gint si, gint el, gint ei, gint tab_size,
                                  gboolean insert_spaces, CodeIntelEditsFunc func, gpointer data);
gboolean __wrap_code_intel_format(AppData* app, EditorTab* tab, gint sl, gint si, gint el, gint ei, gint tab_size,
                                  gboolean insert_spaces, CodeIntelEditsFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[format %d:%d-%d:%d size %d spaces %d: %d]", sl, si, el, ei, tab_size,
                           insert_spaces, format_on);
    if (!format_on) return FALSE;
    format_func = func;
    format_data = data;
    return TRUE;
}

gboolean __wrap_code_intel_code_actions(AppData* app, EditorTab* tab, gint sl, gint si, gint el, gint ei,
                                        CodeIntelActionsFunc func, gpointer data);
gboolean __wrap_code_intel_code_actions(AppData* app, EditorTab* tab, gint sl, gint si, gint el, gint ei,
                                        CodeIntelActionsFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[actions %d:%d-%d:%d: %d]", sl, si, el, ei, actions_on);
    if (!actions_on) return FALSE;
    actions_func = func;
    actions_data = data;
    return TRUE;
}

gboolean __wrap_code_intel_resolve_action(AppData* app, EditorTab* tab, const LspCodeAction* action,
                                          CodeIntelActionFunc func, gpointer data);
gboolean __wrap_code_intel_resolve_action(AppData* app, EditorTab* tab, const LspCodeAction* action,
                                          CodeIntelActionFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[resolve %s: %d]", action->title, resolve_on);
    if (!resolve_on) return FALSE;
    resolve_func = func;
    resolve_data = data;
    return TRUE;
}

gboolean __wrap_code_intel_execute_command(AppData* app, EditorTab* tab, const gchar* command, const gchar* arguments);
gboolean __wrap_code_intel_execute_command(AppData* app, EditorTab* tab, const gchar* command, const gchar* arguments) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[execute %s %s: %d]", command, arguments != NULL ? arguments : "(null)",
                           execute_on);
    return execute_on;
}

void __wrap_code_edits_apply(AppData* app, const LspWorkspaceEdit* edit, gboolean utf8, CodeEditsDoneFunc done,
                             gpointer data);
void __wrap_code_edits_apply(AppData* app, const LspWorkspaceEdit* edit, gboolean utf8, CodeEditsDoneFunc done,
                             gpointer data) {
    guint failed = gtk_side_pick(3) == 0 ? 0 : gtk_side_pick(3) == 0 ? 2 : 1;
    g_string_append_printf(events, "[apply %u files utf8 %d failed %u]", edit->files != NULL ? edit->files->len : 0,
                           utf8, failed);
    if (done != NULL) done(app, 1, 1, failed, data);
}

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(events, "[message %s: %s]", tab != NULL ? tab->name : "(null)", message);
}

typedef struct {
    GtkWidget* win;
    AppData* app;
    EditorTab* tab;
} World;

static GtkWidget* popover_of(World* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->tab->container); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(w->tab->buffer, &a, &b);
    gchar* text = gtk_text_buffer_get_text(w->tab->buffer, &a, &b, TRUE);
    gtk_text_buffer_get_selection_bounds(w->tab->buffer, &a, &b);
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(w->win));
    g_string_append_printf(s, "text '%s' cursor %d:%d-%d:%d focus %s pending format %d actions %d resolve %d\n", text,
                           gtk_text_iter_get_line(&a), gtk_text_iter_get_line_offset(&a), gtk_text_iter_get_line(&b),
                           gtk_text_iter_get_line_offset(&b), focus == NULL ? "none" : focus == w->tab->view ? "view" : G_OBJECT_TYPE_NAME(focus),
                           format_func != NULL, actions_func != NULL, resolve_func != NULL);
    g_free(text);
    GtkWidget* p = popover_of(w);
    if (p != NULL) {
        gchar* dump = widget_dump(p);
        g_string_append_printf(s, "popover visible %d\n%s", gtk_widget_get_visible(p), dump);
        g_free(dump);
    }
    return g_string_free(s, FALSE);
}

static const gchar* const TEXTS[] = {
    "int main(void) {\n    return 0;\n}\n",
    "\tif (x)\n\t\ty();\n",
    "a\n\nlong line here\nb",
    "é𝄞 x\n  y\n",
    "",
};
/* ASCII: overlapping edits (not valid LSP) can put a later one inside a
 * character inserted by another, which aborts GTK (code_edits_apply_buffer) */
static const gchar* const NEW_TEXTS[] = {NULL, "", "X", "two\nlines", "    ", "\t", "Z"};
static const gchar* const TITLES[] = {"Fix it", "Extract function", "<b>bold</b>", "Add #include <stdio.h>", "",
                                      "A very long title for an action that goes on and on and on and on and on and on and on"};
static const gchar* const KINDS[] = {NULL, "", "quickfix", "refactor.extract", "source.organizeImports"};
static const gchar* const DISABLED[] = {NULL, NULL, NULL, NULL, NULL, "", "Selection is empty"};

static LspWorkspaceEdit* some_edit(void) {
    LspWorkspaceEdit* e = g_new0(LspWorkspaceEdit, 1);
    if (gtk_side_pick(4) == 0) return e;
    e->files = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_file_edits_free);
    gint n = 1 + gtk_side_pick(2);
    for (gint i = 0; i < n; i++) {
        LspFileEdits* fe = g_new0(LspFileEdits, 1);
        fe->path = g_strdup_printf("/p/f%d.c", i);
        fe->edits = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
        g_ptr_array_add(e->files, fe);
    }
    return e;
}

static LspCodeAction* some_action(gboolean resolved) {
    LspCodeAction* a = g_new0(LspCodeAction, 1);
    a->title = g_strdup(GTK_SIDE_SOME(TITLES));
    a->kind = g_strdup(GTK_SIDE_SOME(KINDS));
    a->preferred = gtk_side_pick(4) == 0;
    a->disabled = resolved ? NULL : g_strdup(GTK_SIDE_SOME(DISABLED));
    gint what = gtk_side_pick(resolved ? 6 : 5); /* 0 edit, 1 command, 2 both, else neither (to resolve) */
    if (what == 0 || what == 2) a->edit = some_edit();
    if (what == 1 || what == 2) {
        a->command = g_strdup(gtk_side_pick(2) ? "clangd.applyFix" : "organize");
        a->arguments = gtk_side_pick(2) ? g_strdup("[1,\"x\"]") : NULL;
    }
    a->json = g_strdup("{\"title\":\"x\"}");
    return a;
}

static gboolean is_word_char(gunichar c, gpointer data) {
    (void)data;
    return !g_unichar_isspace(c);
}

static void place_cursor(EditorTab* tab) {
    GtkTextIter it, other;
    gint lines = gtk_text_buffer_get_line_count(tab->buffer);
    gtk_text_buffer_get_iter_at_line(tab->buffer, &it, gtk_side_pick(lines));
    gint chars = gtk_text_iter_get_chars_in_line(&it);
    gtk_text_iter_set_line_offset(&it, chars > 0 ? gtk_side_pick(chars) : 0);
    other = it;
    if (gtk_side_pick(3) == 0) { /* a selection */
        gtk_text_buffer_get_iter_at_line(tab->buffer, &other, gtk_side_pick(lines));
        if (!gtk_text_iter_forward_find_char(&other, is_word_char, NULL, NULL)) gtk_text_buffer_get_end_iter(tab->buffer, &other);
    }
    gtk_text_buffer_select_range(tab->buffer, &it, &other);
}

static GPtrArray* format_edits(EditorTab* tab) {
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
    gint n = gtk_side_pick(4);
    if (gtk_side_pick(2) == 0) { /* the cursor's line cut short */
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
        LspTextEdit* e = g_new0(LspTextEdit, 1);
        e->start_line = e->end_line = gtk_text_iter_get_line(&it);
        e->start_col = gtk_side_pick(3);
        e->end_col = 40;
        e->new_text = g_strdup(gtk_side_pick(3) == 0 ? "" : "X");
        g_ptr_array_add(out, e);
        if (gtk_side_pick(2) == 0 && !gtk_text_iter_ends_line(&it)) { /* the cursor moved to the line's end meanwhile */
            gtk_text_iter_forward_to_line_end(&it);
            gtk_text_buffer_place_cursor(tab->buffer, &it);
        }
        n = 0;
    }
    for (gint i = 0; i < n; i++) {
        LspTextEdit* e = g_new0(LspTextEdit, 1);
        e->start_line = gtk_side_pick(5);
        e->start_col = gtk_side_pick(6);
        e->end_line = gtk_side_pick(3) == 0 ? e->start_line + 1 : e->start_line;
        e->end_col = gtk_side_pick(10);
        e->new_text = g_strdup(GTK_SIDE_SOME(NEW_TEXTS));
        g_ptr_array_add(out, e);
    }
    return out;
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        EditorTab* tab = w.tab = g_new0(EditorTab, 1);
        tab->name = g_strdup("main.c");
        tab->path = g_strdup("/p/main.c");
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer, GTK_SIDE_SOME(TEXTS), -1);
        tab->view = gtk_text_view_new_with_buffer(tab->buffer);
        tab->container = gtk_overlay_new();
        gtk_overlay_set_child(GTK_OVERLAY(tab->container), tab->view);
        app->editors = g_list_append(NULL, tab);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 700, 500);
        gtk_window_set_child(GTK_WINDOW(w.win), tab->container);
        app->window = GTK_WINDOW(w.win);
        gtk_window_present(GTK_WINDOW(w.win));
        supports_mask = gtk_side_pick(3) == 0 ? (guint)gtk_side_pick(8) : gtk_side_pick(2) ? 7 : 5;
        format_on = gtk_side_pick(8) != 0;
        actions_on = gtk_side_pick(8) != 0;
        resolve_on = gtk_side_pick(3) != 0;
        execute_on = gtk_side_pick(3) != 0;
        format_func = NULL;
        actions_func = NULL;
        resolve_func = NULL;
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        gtk_widget_grab_focus(tab->view);
        place_cursor(tab);
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            GtkWidget* p = popover_of(&w);
            gboolean shown = p != NULL && gtk_widget_get_visible(p);
            gint what = gtk_side_pick(14);
            /* Mostly the next step of what is running, so that it gets through */
            if (gtk_side_pick(2) != 0) {
                if (format_func != NULL) what = 4;
                else if (actions_func != NULL) what = 5;
                else if (resolve_func != NULL) what = 9;
                else if (shown) what = gtk_side_pick(3) == 0 ? 7 : 6;
            }
            /* Steps with nothing to act on start something instead */
            if (what == 4 && format_func == NULL) what = 0;
            if ((what == 5 || what == 12) && actions_func == NULL) what = shown ? 7 : 2;
            if (what == 9 && resolve_func == NULL) what = shown ? 6 : 2;
            if (!shown && (what == 6 || what == 7 || what == 8)) what = 3;
            CodeNavMessageFunc msg = gtk_side_pick(6) == 0 ? NULL : on_message;
            switch (what) {
            case 0: case 1: {
                gboolean whole = gtk_side_pick(2);
                g_string_append_printf(s, "format whole %d message %d", whole, msg != NULL);
                CALL(code_actions_format)(gtk_side_pick(20) == 0 ? NULL : app, tab, whole, msg);
                break;
            }
            case 2: case 3: {
                g_string_append_printf(s, "show message %d", msg != NULL);
                CALL(code_actions_show)(gtk_side_pick(20) == 0 ? NULL : app, tab, msg);
                break;
            }
            case 4: {
                g_string_append_printf(s, "format answer %d", format_func != NULL);
                if (format_func == NULL) break;
                CodeIntelEditsFunc f = format_func;
                format_func = NULL;
                gboolean answered = gtk_side_pick(5) != 0;
                GPtrArray* edits = answered && gtk_side_pick(4) != 0 ? format_edits(tab) : NULL;
                gboolean utf8 = gtk_side_pick(2);
                /* UTF-8 columns inside a character abort GTK in
                 * code_edits_apply_buffer() (C bug): UTF-16 on such text */
                GtkTextIter ta, tb;
                gtk_text_buffer_get_bounds(tab->buffer, &ta, &tb);
                gchar* all = gtk_text_buffer_get_text(tab->buffer, &ta, &tb, TRUE);
                if (g_utf8_strlen(all, -1) != (glong)strlen(all)) utf8 = FALSE;
                g_free(all);
                g_string_append_printf(s, " answered %d edits %d utf8 %d", answered, edits != NULL ? (gint)edits->len : -1, utf8);
                f(app, tab, answered, edits, utf8, format_data);
                if (edits != NULL) g_ptr_array_unref(edits);
                break;
            }
            case 5: case 12: {
                g_string_append_printf(s, "actions answer %d", actions_func != NULL);
                if (actions_func == NULL) break;
                CodeIntelActionsFunc f = actions_func;
                actions_func = NULL;
                GPtrArray* actions = NULL;
                if (gtk_side_pick(5) != 0) {
                    actions = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_code_action_free);
                    gint n = gtk_side_pick(4) == 0 ? 0 : 1 + gtk_side_pick(gtk_side_pick(3) == 0 ? 12 : 4);
                    for (gint k = 0; k < n; k++) g_ptr_array_add(actions, some_action(FALSE));
                }
                gboolean utf8 = gtk_side_pick(2);
                g_string_append_printf(s, " %d utf8 %d", actions != NULL ? (gint)actions->len : -1, utf8);
                f(app, tab, actions, utf8, actions_data);
                if (actions != NULL) g_ptr_array_unref(actions);
                break;
            }
            case 6: {
                GtkWidget* box = gtk_popover_get_child(GTK_POPOVER(p));
                gint n = 0;
                for (GtkWidget* c = gtk_widget_get_first_child(box); c != NULL; c = gtk_widget_get_next_sibling(c)) n++;
                gint k = n > 0 ? gtk_side_pick(n) : 0;
                g_string_append_printf(s, "click %d of %d", k, n);
                GtkWidget* c = gtk_widget_get_first_child(box);
                for (gint t = 0; t < k && c != NULL; t++) c = gtk_widget_get_next_sibling(c);
                if (c != NULL) g_signal_emit_by_name(c, "clicked");
                break;
            }
            case 7: {
                static const guint KEYS[] = {GDK_KEY_1, GDK_KEY_2, GDK_KEY_3, GDK_KEY_9, GDK_KEY_0, GDK_KEY_KP_1,
                                             GDK_KEY_KP_2, GDK_KEY_KP_9, GDK_KEY_a, GDK_KEY_Return};
                guint k = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = gtk_side_pick(3) == 0 ? (gtk_side_pick(2) ? GDK_CONTROL_MASK : GDK_ALT_MASK)
                                     : gtk_side_pick(4) == 0 ? GDK_SHIFT_MASK : 0;
                gboolean handled = FALSE;
                GListModel* list = gtk_widget_observe_controllers(p);
                for (guint c = 0; c < g_list_model_get_n_items(list) && !handled; c++) {
                    GtkEventController* ctl = g_list_model_get_item(list, c);
                    if (GTK_IS_EVENT_CONTROLLER_KEY(ctl)) g_signal_emit_by_name(ctl, "key-pressed", k, 0, mods, &handled);
                    g_object_unref(ctl);
                }
                g_object_unref(list);
                g_string_append_printf(s, "key %s %u: %d", gdk_keyval_name(k), mods, handled);
                break;
            }
            case 8:
                g_string_append(s, "popdown");
                gtk_popover_popdown(GTK_POPOVER(p));
                break;
            case 9: {
                g_string_append_printf(s, "resolve answer %d", resolve_func != NULL);
                if (resolve_func == NULL) break;
                CodeIntelActionFunc f = resolve_func;
                resolve_func = NULL;
                LspCodeAction* a = gtk_side_pick(4) == 0 ? NULL : some_action(TRUE);
                g_string_append_printf(s, " %s", a != NULL ? a->title : "(null)");
                f(app, tab, a, gtk_side_pick(2), resolve_data);
                lsp_code_action_free(a);
                break;
            }
            case 10: {
                gint k = gtk_side_pick(6);
                if (k == 0) {
                    if (g_list_find(app->editors, tab) != NULL) app->editors = g_list_remove(app->editors, tab);
                    else app->editors = g_list_append(app->editors, tab);
                    g_string_append_printf(s, "tab open %d", g_list_find(app->editors, tab) != NULL);
                } else if (k == 1) {
                    gtk_text_buffer_set_text(tab->buffer, GTK_SIDE_SOME(TEXTS), -1);
                    g_string_append(s, "text");
                } else if (k == 2) {
                    supports_mask = gtk_side_pick(8);
                    format_on = gtk_side_pick(4) != 0;
                    actions_on = gtk_side_pick(4) != 0;
                    resolve_on = gtk_side_pick(3) != 0;
                    execute_on = gtk_side_pick(3) != 0;
                    g_string_append_printf(s, "server %u %d %d %d %d", supports_mask, format_on, actions_on, resolve_on,
                                           execute_on);
                } else {
                    place_cursor(tab);
                    g_string_append(s, "cursor");
                }
                break;
            }
            case 11: {
                gint size = -1;
                gboolean spaces = CALL(code_actions_indent_spaces)(gtk_side_pick(10) == 0 ? NULL : tab->buffer,
                                                                   gtk_side_pick(4) == 0 ? NULL : &size);
                g_string_append_printf(s, "indent spaces %d size %d", spaces, size);
                break;
            }
            default:
                g_string_append(s, "idle");
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_append_printf(s, "events %s\n", events->str);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        /* Pending answers are dropped with the tab (their data leaks, as in code_intel) */
        format_func = NULL;
        actions_func = NULL;
        resolve_func = NULL;
        GtkWidget* p = popover_of(&w);
        if (p != NULL) gtk_popover_popdown(GTK_POPOVER(p));
        gtk_side_wait(w.win, 30);
        g_list_free(app->editors);
        app->editors = NULL;
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        /* tab and app are kept: an idle may still read them */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_actions", run);
}
