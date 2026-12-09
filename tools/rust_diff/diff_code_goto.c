/* Differential test of code_goto: the C of HEAD (c_ prefix) and the Rust
 * port, side by side on the same random sequences.
 *
 * A tab of a source file (C, Python, text) in a temporary project, random
 * text and cursor; the language server is a fake: code_intel_provides()
 * (a server, none), code_intel_request() (the parameters built and
 * recorded; the request refused, or kept and answered at a later step
 * with a failure, nothing, one place, several, the word itself among
 * them, LocationLinks; or dropped), code_intel_server_column(),
 * code_intel_byte_index() and code_intel_server_label() wrapped, as are
 * code_nav_jump() (a tab, none) and code_refs_show_implementations().
 * Steps: go to the implementation / type definition (with or without a
 * message callback), an answer, a drop, the cursor moved, the text
 * changed. Compared after each step: the calls of the fakes, the
 * messages, what is destroyed.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_provides -Wl,--wrap=code_intel_request
 *   -Wl,--wrap=code_intel_server_column -Wl,--wrap=code_intel_byte_index
 *   -Wl,--wrap=code_intel_server_label -Wl,--wrap=code_nav_jump
 *   -Wl,--wrap=code_refs_show_implementations"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_goto.h"
#include "code/code_intel.h"
#include "code/code_refs.h"
#include "code/lsp_protocol.h"
#include "formats/json_view.h"
#include "gtk_side.h"

gboolean c_code_goto_implementation(AppData* app, EditorTab* tab, gboolean type_definition,
                                    CodeNavMessageFunc message);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* project;
static gint provides_mode; /* 0 none, 1 a server */
static gint request_mode;  /* 0 refused, 1 kept */
static gint jump_mode;     /* 0 NULL, 1 the tab, 2 another tab */
static EditorTab* other_tab;

typedef struct {
    CodeIntelResultFunc func;
    gpointer data;
    GDestroyNotify destroy;
    EditorTab* tab;
} Pending;
static GPtrArray* pending;

static gchar* fix(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GRegex* re = g_regex_new(g_regex_escape_string(project, -1), 0, 0, NULL);
    gchar* out = g_regex_replace_literal(re, text, -1, 0, "<project>", 0, NULL);
    g_regex_unref(re);
    return out;
}

gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[provides %d %s: %d]", when, provider, provides_mode);
    return provides_mode != 0;
}

gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy);
gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy) {
    gboolean utf8 = gtk_side_pick(2);
    gchar* path = g_canonicalize_filename(tab->path, NULL);
    gchar* json = params(app, tab, path, utf8, data);
    gchar* shown = fix(json);
    g_string_append_printf(events, "[request %d %s %s utf8 %d: %s]", when, provider, method, utf8, shown);
    g_free(shown);
    g_free(json);
    g_free(path);
    if (request_mode == 0) {
        if (destroy != NULL) destroy(data);
        return 0;
    }
    Pending* p = g_new0(Pending, 1);
    p->func = func;
    p->data = data;
    p->destroy = destroy;
    p->tab = tab;
    g_ptr_array_add(pending, p);
    return 40 + pending->len;
}

gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8);
gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8) {
    (void)app;
    (void)path;
    return index * 2 + line + (utf8 ? 1000 : 0);
}

static gint byte_shift;
gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8);
gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8) {
    (void)app;
    gchar* shown = fix(path);
    g_string_append_printf(events, "[byte %s:%d:%d %d]", shown, line, column, utf8);
    g_free(shown);
    return column + byte_shift;
}

static const gchar* server_label;
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return g_strdup(server_label);
}

EditorTab* __wrap_code_nav_jump(AppData* app, EditorTab* from, const gchar* path, gint line, gint index);
EditorTab* __wrap_code_nav_jump(AppData* app, EditorTab* from, const gchar* path, gint line, gint index) {
    (void)app;
    gchar* shown = fix(path);
    g_string_append_printf(events, "[jump from %s to %s:%d:%d]", from->name, shown, line, index);
    g_free(shown);
    return jump_mode == 0 ? NULL : jump_mode == 1 ? from : other_tab;
}

void __wrap_code_refs_show_implementations(AppData* app, EditorTab* tab, CodeNavMessageFunc message,
                                           const gchar* name, GPtrArray* locations);
void __wrap_code_refs_show_implementations(AppData* app, EditorTab* tab, CodeNavMessageFunc message,
                                           const gchar* name, GPtrArray* locations) {
    (void)app;
    g_string_append_printf(events, "[implementations of %s from %s message %d:", name, tab->name, message != NULL);
    for (guint i = 0; i < locations->len; i++) {
        LspLocation* loc = g_ptr_array_index(locations, i);
        gchar* shown = fix(loc->path);
        g_string_append_printf(events, " %s:%d:%d", shown, loc->line, loc->column);
        g_free(shown);
    }
    g_string_append(events, "]");
}

static void on_message(EditorTab* tab, const gchar* message) {
    gchar* shown = fix(message);
    g_string_append_printf(events, "[message %s: %s]", tab != NULL ? tab->name : "(null)", shown);
    g_free(shown);
}

static const gchar* const C_TEXTS[] = {
    "int count(struct node* n) {\n    return n->value + other_count(n);\n}\n",
    "#define MAX 3\nstatic int é_var = MAX;\n  \nvoid f(void) { g(); }\n",
    "x\n\n_private ident2 3abc\n",
    "",
};
static const gchar* const PY_TEXTS[] = {"class Tool:\n    def run(self):\n        return self.helper()\n",
                                        "import os\nos.path.join('a', \"b\")\n"};

static gint word_start, word_end;

/* A location of the answer: the tab's file (sometimes the word itself),
 * another file of the project, a file elsewhere */
static void add_location(GString* json, EditorTab* tab, gint line, gint start, gboolean link) {
    gint where = gtk_side_pick(4);
    gchar* uri;
    gint l = gtk_side_pick(6);
    gint col = gtk_side_pick(12);
    if (where == 0) {
        uri = g_strdup_printf("file://%s", tab->path);
        if (gtk_side_pick(2)) { /* at and around the word under the cursor */
            static const gint SHIFT[] = {-1, 0, 0, 1};
            l = line;
            col = gtk_side_pick(3) == 0 ? start + gtk_side_pick(4) - 1
                  : (gtk_side_pick(2) ? word_start : word_end) + SHIFT[gtk_side_pick(4)];
        }
    } else if (where == 1) {
        uri = g_strdup_printf("file://%s/src/other.c", project);
    } else if (where == 2) {
        uri = g_strdup_printf("file://%s/deep/dir/impl.py", project);
    } else {
        uri = g_strdup("file:///usr/include/stdio.h");
    }
    if (link) {
        g_string_append_printf(json,
                               "{\"targetUri\":\"%s\",\"targetRange\":{\"start\":{\"line\":%d,\"character\":0},"
                               "\"end\":{\"line\":%d,\"character\":9}},\"targetSelectionRange\":{\"start\":{\"line\":%d,"
                               "\"character\":%d},\"end\":{\"line\":%d,\"character\":%d}}}",
                               uri, l, l + 2, l, col, l, col + 3);
    } else {
        g_string_append_printf(json,
                               "{\"uri\":\"%s\",\"range\":{\"start\":{\"line\":%d,\"character\":%d},\"end\":{\"line\":%d,"
                               "\"character\":%d}}}",
                               uri, l, col, l, col + 3);
    }
    g_free(uri);
}

static gint cursor_line, cursor_index;

/* The JSON of an answer, or NULL for a failure */
static gchar* answer_json(EditorTab* tab) {
    gint what = gtk_side_pick(7);
    if (what == 0) return NULL;
    if (what == 1) return g_strdup("null");
    if (what == 2) return g_strdup("[]");
    GString* json = g_string_new(NULL);
    if (what == 3) {
        add_location(json, tab, cursor_line, cursor_index, FALSE);
        return g_string_free(json, FALSE);
    }
    gboolean link = what == 6;
    gint n = 1 + gtk_side_pick(4);
    g_string_append_c(json, '[');
    for (gint i = 0; i < n; i++) {
        if (i > 0) g_string_append_c(json, ',');
        add_location(json, tab, cursor_line, cursor_index, link);
    }
    g_string_append_c(json, ']');
    return g_string_free(json, FALSE);
}

static gboolean is_word_char(gunichar c, gpointer data) {
    (void)data;
    return g_unichar_isalnum(c);
}

static void place_cursor(EditorTab* tab) {
    GtkTextIter it;
    gint lines = gtk_text_buffer_get_line_count(tab->buffer);
    gtk_text_buffer_get_iter_at_line(tab->buffer, &it, gtk_side_pick(lines + 1));
    gint chars = gtk_text_iter_get_chars_in_line(&it);
    gtk_text_iter_set_line_offset(&it, chars > 0 ? gtk_side_pick(chars) : 0);
    /* Mostly on a word: the requests go out */
    if (gtk_side_pick(3) != 0 && !g_unichar_isalnum(gtk_text_iter_get_char(&it))) {
        if (!gtk_text_iter_forward_find_char(&it, is_word_char, NULL, NULL)) gtk_text_buffer_get_start_iter(tab->buffer, &it);
    }
    gtk_text_buffer_place_cursor(tab->buffer, &it);
    cursor_line = gtk_text_iter_get_line(&it);
    cursor_index = gtk_text_iter_get_line_index(&it);
    /* The bytes of the word around the cursor, for answers on its edges */
    GtkTextIter a = it, b = it;
    while (!gtk_text_iter_starts_line(&a)) {
        GtkTextIter p = a;
        gtk_text_iter_backward_char(&p);
        if (!is_word_char(gtk_text_iter_get_char(&p), NULL) && gtk_text_iter_get_char(&p) != '_') break;
        a = p;
    }
    while (!gtk_text_iter_ends_line(&b) && (is_word_char(gtk_text_iter_get_char(&b), NULL) || gtk_text_iter_get_char(&b) == '_')) {
        gtk_text_iter_forward_char(&b);
    }
    word_start = gtk_text_iter_get_line_index(&a);
    word_end = gtk_text_iter_get_line_index(&b);
}

static void make_project(void) {
    project = g_dir_make_tmp("goto-XXXXXX", NULL);
    gchar* git = g_build_filename(project, ".git", NULL);
    g_mkdir(git, 0755);
    g_free(git);
}

static void remove_project(void) {
    gchar* git = g_build_filename(project, ".git", NULL);
    g_rmdir(git);
    g_free(git);
    g_rmdir(project);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    pending = g_ptr_array_new_with_free_func(g_free);
    make_project();
    AppData* app = g_new0(AppData, 1);
    other_tab = g_new0(EditorTab, 1);
    other_tab->name = g_strdup("other.c");
    static const gchar* const NAMES[] = {"main.c", "tool.py", "notes.txt", "src/lib.c", "main.c", "src/lib.c", "main.c"};
    for (guint round = 0; round < rounds; round++) {
        EditorTab* tab = g_new0(EditorTab, 1);
        gint k = gtk_side_pick(G_N_ELEMENTS(NAMES));
        tab->path = gtk_side_pick(25) == 0 ? NULL : g_build_filename(project, NAMES[k], NULL);
        tab->name = g_strdup(NAMES[k]);
        tab->buffer = gtk_side_pick(15) == 0 ? NULL : gtk_text_buffer_new(NULL);
        if (tab->buffer != NULL) {
            gtk_text_buffer_set_text(tab->buffer, k == 1 ? GTK_SIDE_SOME(PY_TEXTS) : GTK_SIDE_SOME(C_TEXTS), -1);
            place_cursor(tab);
        }
        provides_mode = gtk_side_pick(8) != 0;
        request_mode = gtk_side_pick(8) != 0;
        server_label = gtk_side_pick(3) == 0 ? NULL : "clangd";
        g_ptr_array_set_size(pending, 0);
        GString* s = g_string_new(NULL);
        gint steps = 3 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            g_string_truncate(events, 0);
            gint what = gtk_side_pick(14);
            gboolean answer_step = what == 3 || what == 4 || what >= 9;
            if (answer_step && pending->len == 0) what = gtk_side_pick(3); /* a goto: something to answer */
            switch (what) {
            case 0: case 1: case 2: {
                gboolean type = gtk_side_pick(2);
                gboolean with_message = gtk_side_pick(5) != 0;
                gboolean with_app = gtk_side_pick(15) != 0;
                gboolean with_tab = gtk_side_pick(15) != 0;
                gboolean r = CALL(code_goto_implementation)(with_app ? app : NULL, with_tab ? tab : NULL, type,
                                                            with_message ? on_message : NULL);
                g_string_append_printf(s, "goto type %d message %d app %d tab %d: %d", type, with_message, with_app,
                                       with_tab, r);
                break;
            }
            case 3: case 4: case 9: case 10: case 11: case 12: case 13: {
                g_string_append_printf(s, "answer of %u", pending->len);
                if (pending->len == 0) break;
                Pending* p = g_ptr_array_steal_index(pending, gtk_side_pick((gint)pending->len));
                byte_shift = gtk_side_pick(4) == 0 ? 2 * gtk_side_pick(2) - 1 : 0;
                jump_mode = gtk_side_pick(3);
                gchar* json = answer_json(p->tab);
                JsonValue* v = json != NULL ? json_value_parse(json, strlen(json), NULL) : NULL;
                gboolean utf8 = gtk_side_pick(2);
                gchar* shown = fix(json);
                g_string_append_printf(s, ": %s shift %d jump %d utf8 %d", shown, byte_shift, jump_mode, utf8);
                g_free(shown);
                p->func(app, p->tab, v, utf8, p->data);
                if (p->destroy != NULL) p->destroy(p->data);
                if (v != NULL) json_value_free(v);
                g_free(json);
                g_free(p);
                break;
            }
            case 5: {
                g_string_append_printf(s, "drop of %u", pending->len);
                if (pending->len == 0) break;
                Pending* p = g_ptr_array_steal_index(pending, gtk_side_pick((gint)pending->len));
                if (p->destroy != NULL) p->destroy(p->data);
                g_free(p);
                break;
            }
            case 6:
                if (tab->buffer != NULL) place_cursor(tab);
                g_string_append_printf(s, "cursor %d:%d", cursor_line, cursor_index);
                break;
            case 7:
                provides_mode = gtk_side_pick(8) != 0;
                request_mode = gtk_side_pick(8) != 0;
                g_string_append_printf(s, "server provides %d requests %d", provides_mode, request_mode);
                break;
            default:
                if (tab->buffer != NULL) {
                    gtk_text_buffer_set_text(tab->buffer, GTK_SIDE_SOME(C_TEXTS), -1);
                    place_cursor(tab);
                }
                g_string_append(s, "text");
                break;
            }
            g_string_append_printf(s, "\nevents %s\n", events->str);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        /* The requests left are dropped with the tab */
        for (guint k2 = 0; k2 < pending->len; k2++) {
            Pending* p = g_ptr_array_index(pending, k2);
            if (p->destroy != NULL) p->destroy(p->data);
        }
        g_ptr_array_set_size(pending, 0);
        g_clear_object(&tab->buffer);
        g_free(tab->path);
        g_free(tab->name);
        g_free(tab);
    }
    remove_project();
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_goto", run);
}
