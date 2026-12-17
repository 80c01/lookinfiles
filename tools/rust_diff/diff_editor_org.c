/* Differential test of editor_org (tools/rust_difftest.sh
 * src/editor/editor_org.c), on the frame of gtk_side.h.
 *
 * Each round: one editor tab (a text view in a window, an EditorModeState
 * with a Notepad status label) on an Org file (.org, .ORG), a text file or
 * no name, Org-mode turned off at times (text_mode), in each mode; random
 * Org lines: headings of levels 1-4 with TODO keywords, priorities, tags,
 * statistics cookies, #+TODO / #+STARTUP lines, drawers, CLOCK lines,
 * planning lines, timestamps (active, inactive, with times, repeaters),
 * plain and ordered lists, checkboxes, tables and rules, links (web,
 * internal, files that exist or not, directories), blocks, templates
 * ("<s"), wide characters. orgmode_editor_init() at the start.
 *
 * Random steps:
 * - orgmode_editor_handle_key() with the Org keys and their modifiers
 *   (often with the cursor on a heading, a list, a table or a timestamp first), Tab, Shift+Tab, ISO_Left_Tab, Enter,
 *   keypad Enter, arrows with Alt / Shift / Ctrl, C-c then a second key
 *   (letters, punctuation, C-c, C-g, Escape, C-x then i / o / others, /
 *   then t / r / others, , then letters / space / others), Ctrl+Space,
 *   modifiers alone, others; with the Emacs prefix set, a NULL mode state,
 *   Vim inserting or not;
 * - orgmode_editor_claims_key(), orgmode_editor_command() (every name and
 *   unknown ones), orgmode_editor_add_command_names(),
 *   orgmode_editor_reset_visibility(), orgmode_editor_is_org() (NULL too);
 * - the cursor moved anywhere (onto hidden lines too), a selection, text
 *   typed or deleted, the mode, name or text mode changed;
 * - Emacs prompts answered (emacs_prompt() a fake keeping the callback):
 *   dates, "none", bad dates, tags, links, descriptions, regexps (bad too).
 * Compared after each step: the return values, the text, cursor and
 * selection, the hidden lines, the global visibility state, the prefix,
 * the echo (Emacs, Vim, Notepad label), the fakes' calls (prompts with
 * their completions, label updates, files opened, URIs launched).
 * The clock is fixed (g_date_time_new_now_local() wrapped).
 *
 * Build: EXTRA_CFLAGS="-Dorgmode_editor_is_org=c_orgmode_editor_is_org
 *   -Dorgmode_editor_init=c_orgmode_editor_init
 *   -Dorgmode_editor_reset_visibility=c_orgmode_editor_reset_visibility
 *   -Dorgmode_editor_handle_key=c_orgmode_editor_handle_key
 *   -Dorgmode_editor_claims_key=c_orgmode_editor_claims_key
 *   -Dorgmode_editor_command=c_orgmode_editor_command
 *   -Dorgmode_editor_add_command_names=c_orgmode_editor_add_command_names"
 *   (declared in editor_modes_private.h)
 *   EXTRA_LDFLAGS="-Wl,--wrap=emacs_echo -Wl,--wrap=vim_echo
 *   -Wl,--wrap=emacs_prompt -Wl,--wrap=emacs_prompt_set_completions
 *   -Wl,--wrap=vim_is_inserting -Wl,--wrap=editor_tab_label_update
 *   -Wl,--wrap=editor_open_file -Wl,--wrap=gtk_uri_launcher_launch
 *   -Wl,--wrap=g_date_time_new_now_local"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "gtk_side.h"
#include <string.h>

gboolean c_orgmode_editor_is_org(EditorTab* tab);
void c_orgmode_editor_init(EditorTab* tab);
void c_orgmode_editor_reset_visibility(EditorTab* tab);
gboolean c_orgmode_editor_handle_key(AppData* app, EditorTab* tab, guint keyval, GdkModifierType state);
gboolean c_orgmode_editor_claims_key(EditorTab* tab, guint keyval, GdkModifierType state);
gboolean c_orgmode_editor_command(EditorTab* tab, const gchar* name);
void c_orgmode_editor_add_command_names(EditorTab* tab, GPtrArray* names);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean inserting;
static gchar* side_dir;

typedef struct {
    EditorTab* tab;
    EmacsPromptFunc cb;
    gchar* data;
    gchar* prompt;
} Prompt;
static Prompt prompt;

static gchar* masked(const gchar* s) {
    if (s == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(s, side_dir, -1);
    gchar* out = g_strjoinv("<dir>", parts);
    g_strfreev(parts);
    return out;
}

void __wrap_emacs_echo(EditorTab* tab, const gchar* msg);
void __wrap_emacs_echo(EditorTab* tab, const gchar* msg) {
    (void)tab;
    gchar* m = masked(msg);
    g_string_append_printf(events, "[emacs '%s']", m);
    g_free(m);
}

void __wrap_vim_echo(EditorTab* tab, const gchar* msg);
void __wrap_vim_echo(EditorTab* tab, const gchar* msg) {
    (void)tab;
    gchar* m = masked(msg);
    g_string_append_printf(events, "[vim '%s']", m);
    g_free(m);
}

void __wrap_emacs_prompt(EditorTab* tab, const gchar* text, const gchar* initial, EmacsPromptFunc cb, gchar* data);
void __wrap_emacs_prompt(EditorTab* tab, const gchar* text, const gchar* initial, EmacsPromptFunc cb, gchar* data) {
    g_string_append_printf(events, "[prompt '%s' '%s' %s]", text, initial, data != NULL ? data : "(null)");
    g_free(prompt.data);
    g_free(prompt.prompt);
    prompt = (Prompt){tab, cb, data, g_strdup(text)};
}

void __wrap_emacs_prompt_set_completions(EditorTab* tab, GPtrArray* candidates, gboolean last_word);
void __wrap_emacs_prompt_set_completions(EditorTab* tab, GPtrArray* candidates, gboolean last_word) {
    (void)tab;
    g_string_append_printf(events, "[completions %d:", last_word);
    for (guint i = 0; candidates != NULL && i < candidates->len; i++) {
        g_string_append_printf(events, " '%s'", (const gchar*)g_ptr_array_index(candidates, i));
    }
    g_string_append(events, "]");
    if (candidates != NULL) g_ptr_array_unref(candidates);
}

gboolean __wrap_vim_is_inserting(EditorTab* tab);
gboolean __wrap_vim_is_inserting(EditorTab* tab) {
    (void)tab;
    return inserting;
}

void __wrap_editor_tab_label_update(EditorTab* tab);
void __wrap_editor_tab_label_update(EditorTab* tab) {
    (void)tab;
    g_string_append(events, "[label]");
}

void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full) {
    (void)app;
    gchar* m = masked(full);
    g_string_append_printf(events, "[open %s %s]", name, m);
    g_free(m);
}

void __wrap_gtk_uri_launcher_launch(GtkUriLauncher* self, GtkWindow* parent, GCancellable* cancellable,
                                    GAsyncReadyCallback callback, gpointer user_data);
void __wrap_gtk_uri_launcher_launch(GtkUriLauncher* self, GtkWindow* parent, GCancellable* cancellable,
                                    GAsyncReadyCallback callback, gpointer user_data) {
    (void)cancellable;
    (void)callback;
    (void)user_data;
    gchar* m = masked(gtk_uri_launcher_get_uri(self));
    g_string_append_printf(events, "[launch %s %d]", m, parent != NULL);
    g_free(m);
}

GDateTime* __wrap_g_date_time_new_now_local(void);
GDateTime* __wrap_g_date_time_new_now_local(void) {
    return g_date_time_new_local(2026, 11, 4, 10, 7, 30);
}

static const gchar* const NAMES[] = {"notes.org", "TODO.ORG", "a.org", "notes.txt", "Makefile", NULL};
static const gchar* const LINES[] = {
    "* TODO Write the report :work:",
    "** DONE [#A] Call Bob :phone:home:",
    "*** NEXT Sub task [1/3]",
    "* Heading without keyword",
    "** Child [50%]",
    "**** Deep one",
    "* WAIT Waiting [#C]",
    "#+TODO: TODO NEXT WAIT | DONE CANCELLED",
    "#+STARTUP: overview",
    "#+STARTUP: content",
    "#+STARTUP: showall",
    "#+TITLE: Notes",
    ":PROPERTIES:",
    ":ID: 42",
    ":END:",
    ":LOGBOOK:",
    "CLOCK: [2026-11-01 Sun 09:00]--[2026-11-01 Sun 10:30] =>  1:30",
    "CLOCK: [2026-11-03 Tue 08:00]",
    "SCHEDULED: <2026-11-02 Mon>",
    "DEADLINE: <2026-11-05 Thu 12:00> SCHEDULED: <2026-11-02 Mon>",
    "Meeting <2026-11-02 Mon 10:00-11:00> here",
    "Repeat <2026-11-02 Mon +1w> and [2026-10-30 Fri]",
    "- item one",
    "- [ ] box",
    "- [X] done box",
    "  - nested item",
    "+ plus item",
    "1. first",
    "2) second",
    "- ",
    "| a | b |",
    "|---+---|",
    "| 1 | é |",
    "|",
    "See [[https://example.org][the site]] now",
    "Mail [[mailto:a@b.c]]",
    "Go [[*Heading without keyword]]",
    "Go [[*Missing]]",
    "File [[file:other.org]] and [[./notes.txt]]",
    "Dir [[file:sub]] gone [[../nowhere.txt]]",
    "Home [[~/x.org]] search [[file:other.org::*Head]]",
    "Image [[file:pic.png]] abs [[/nonexistent/z.org]]",
    "#+begin_src c",
    "int x;",
    "#+end_src",
    "<s",
    "",
    "",
    "plain text ＷＩＤＥ",
    "Some words",
};
static const gchar* const ANSWERS[] = {"today", "+3", "+2w", "mon", "2026-11-02 10:00", "none", "remove", "garbage",
                                       "", "a:b", "x y", "work", "https://e.org", "*Heading without keyword",
                                       "   ", "file:other.org", "TODO", "[", "a.*b", "desc", "NOW"};
static const gchar* const TYPED[] = {"a", "* ", "\n", "", " ", "|", "-", "[", "TODO ", "x\n", "é", "1."};
static const gchar* const COMMANDS[] = {
    "org-cycle", "org-global-cycle", "org-shifttab", "org-show-all", "org-fold-show-all", "org-todo",
    "org-priority-up", "org-priority-down", "org-set-tags-command", "org-schedule", "org-deadline",
    "org-time-stamp", "org-timestamp", "org-time-stamp-inactive", "org-timestamp-inactive",
    "org-insert-heading", "org-insert-heading-respect-content", "org-insert-todo-heading",
    "org-insert-todo-heading-respect-content", "org-toggle-heading", "org-promote-subtree",
    "org-demote-subtree", "org-do-promote", "org-do-demote", "org-move-subtree-up", "org-move-subtree-down",
    "org-toggle-checkbox", "org-ctrl-c-ctrl-c", "org-ctrl-c-minus", "org-update-statistics-cookies",
    "org-clock-in", "org-clock-out", "org-insert-link", "org-open-at-point", "org-next-visible-heading",
    "org-previous-visible-heading", "org-forward-heading-same-level", "org-backward-heading-same-level",
    "outline-up-heading", "org-up-heading", "org-show-todo-tree", "org-sparse-tree", "org-occur",
    "org-table-align", "org-nothing", "", NULL};

static const guint KEYS[] = {GDK_KEY_Tab, GDK_KEY_ISO_Left_Tab, GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_Left,
                             GDK_KEY_Right, GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_c, GDK_KEY_C, GDK_KEY_space,
                             GDK_KEY_Shift_L, GDK_KEY_Control_R, GDK_KEY_ISO_Level3_Shift, GDK_KEY_Num_Lock,
                             GDK_KEY_a, GDK_KEY_Escape, GDK_KEY_Home};
/* Second keys after C-c (and its sub-prefixes) */
static const guint KEYS2[] = {GDK_KEY_c, GDK_KEY_t, GDK_KEY_s, GDK_KEY_d, GDK_KEY_period, GDK_KEY_exclam,
                              GDK_KEY_l, GDK_KEY_o, GDK_KEY_n, GDK_KEY_p, GDK_KEY_f, GDK_KEY_b, GDK_KEY_u,
                              GDK_KEY_q, GDK_KEY_minus, GDK_KEY_asterisk, GDK_KEY_numbersign, GDK_KEY_comma,
                              GDK_KEY_slash, GDK_KEY_x, GDK_KEY_g, GDK_KEY_Escape, GDK_KEY_i, GDK_KEY_r,
                              GDK_KEY_space, GDK_KEY_A, GDK_KEY_B, GDK_KEY_z, GDK_KEY_1, GDK_KEY_T, GDK_KEY_F5,
                              GDK_KEY_Tab, GDK_KEY_Num_Lock, GDK_KEY_Shift_L};

/* The keys of Org-mode with their modifiers */
typedef struct {
    guint keyval;
    GdkModifierType mods;
} Combo;
#define A GDK_ALT_MASK
#define S GDK_SHIFT_MASK
#define K GDK_CONTROL_MASK
static const Combo COMBOS[] = {
    {GDK_KEY_Tab, 0}, {GDK_KEY_Tab, 0}, {GDK_KEY_ISO_Left_Tab, S}, {GDK_KEY_Tab, S}, {GDK_KEY_Return, 0},
    {GDK_KEY_KP_Enter, 0}, {GDK_KEY_Return, A}, {GDK_KEY_Return, A | S}, {GDK_KEY_Return, K}, {GDK_KEY_Return, K | S},
    {GDK_KEY_Return, A | K}, {GDK_KEY_Left, A}, {GDK_KEY_Right, A}, {GDK_KEY_Up, A}, {GDK_KEY_Down, A},
    {GDK_KEY_Left, A | S}, {GDK_KEY_Right, A | S}, {GDK_KEY_Up, A | S}, {GDK_KEY_Down, A | S},
    {GDK_KEY_Left, S}, {GDK_KEY_Right, S}, {GDK_KEY_Up, S}, {GDK_KEY_Down, S}, {GDK_KEY_Left, A | K},
    {GDK_KEY_Up, S | K}, {GDK_KEY_space, K}, {GDK_KEY_space, K | S}, {GDK_KEY_c, K}, {GDK_KEY_C, K},
    {GDK_KEY_c, K | A}, {GDK_KEY_Num_Lock, 0}, {GDK_KEY_Shift_L, S}, {GDK_KEY_Tab, K}, {GDK_KEY_a, 0}};
#undef A
#undef S
#undef K

static AppData* app;
static EditorTab tab;
static EditorModeState st;
static GtkWidget* win;

static void state_dump(GString* s) {
    GtkTextBuffer* b = tab.buffer;
    GtkTextIter a, e, c, sb;
    gtk_text_buffer_get_bounds(b, &a, &e);
    gchar* text = gtk_text_buffer_get_slice(b, &a, &e, TRUE);
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_get_iter_at_mark(b, &sb, gtk_text_buffer_get_selection_bound(b));
    g_string_append_printf(s, "\ntext <%s>\ncursor %d sel %d undo %d", text, gtk_text_iter_get_offset(&c),
                           gtk_text_iter_get_offset(&sb), gtk_text_buffer_get_can_undo(b));
    g_free(text);
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), "org_folded");
    g_string_append(s, "\nhidden");
    if (t != NULL) {
        /* the tagged ranges, by offsets */
        GtkTextIter it = a;
        do {
            if (gtk_text_iter_starts_tag(&it, t) || (gtk_text_iter_is_start(&it) && gtk_text_iter_has_tag(&it, t))) {
                g_string_append_printf(s, " [%d", gtk_text_iter_get_offset(&it));
            }
            if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
        } while (gtk_text_iter_forward_to_tag_toggle(&it, t));
    } else {
        g_string_append(s, " (no tag)");
    }
    g_string_append_printf(s, "\nglobal %d prefix %d revealing %d label '%s'",
                           GPOINTER_TO_INT(g_object_get_data(G_OBJECT(b), "org_editor_global_fold")), st.org_prefix,
                           st.org_revealing, gtk_label_get_label(GTK_LABEL(st.np_status_label)));
    gchar* ev = masked(events->str);
    g_string_append_printf(s, "\n%s", ev);
    g_free(ev);
    g_string_truncate(events, 0);
}

static const gchar* const NEEDLES[] = {"[[", "<2026", "[2026", "| ", "- ", "* ", "#+", ":END:", "CLOCK", "<s",
                                       "* ", "** ", ":0", "[ ]", "1. "};

static gint random_mode(void) {
    gint m = gtk_side_pick(6);
    return m > 3 ? EDITOR_MODE_ORGMODE : m;
}

static void move_cursor(void) {
    GtkTextIter it, other;
    gint n = gtk_text_buffer_get_char_count(tab.buffer);
    gtk_text_buffer_get_iter_at_offset(tab.buffer, &it, gtk_side_pick(n + 1));
    if (gtk_side_pick(2) == 0) {
        /* into a link, a timestamp, a table, an item, a heading... */
        GtkTextIter s, ms, me;
        gtk_text_buffer_get_start_iter(tab.buffer, &s);
        const gchar* needle = NEEDLES[gtk_side_pick(G_N_ELEMENTS(NEEDLES))];
        gint skip = gtk_side_pick(3);
        while (gtk_text_iter_forward_search(&s, needle, 0, &ms, &me, NULL)) {
            it = ms;
            gtk_text_iter_forward_chars(&it, gtk_side_pick(3) == 0 ? gtk_side_pick(26) : gtk_side_pick(6));
            if (skip-- <= 0) break;
            s = me;
        }
    }
    if (gtk_side_pick(3) == 0) gtk_text_iter_set_line_offset(&it, 0);
    if (gtk_side_pick(3) == 0 && !gtk_text_iter_ends_line(&it)) gtk_text_iter_forward_to_line_end(&it);
    if (gtk_side_pick(6) == 0) {
        gtk_text_buffer_get_iter_at_offset(tab.buffer, &other, gtk_side_pick(n + 1));
        gtk_text_buffer_select_range(tab.buffer, &it, &other);
    } else {
        gtk_text_buffer_place_cursor(tab.buffer, &it);
    }
}

static void answer_prompt(GString* s) {
    if (prompt.cb == NULL) {
        g_string_append(s, " no prompt");
        return;
    }
    Prompt p = prompt;
    prompt = (Prompt){0};
    /* mostly an answer that fits the question */
    static const gchar* const DATES[] = {"today", "+3", "+2w", "mon", "2026-11-02 10:00", "none", "remove", "nope", ""};
    static const gchar* const TAGS[] = {"a:b", "x y", "work", "", ":c:"};
    static const gchar* const LINKS[] = {"https://e.org", "*Heading without keyword", "   ", "file:other.org", ""};
    static const gchar* const REGEXPS[] = {"TODO", "[", "a.*b", "", "Call"};
    const gchar* answer = ANSWERS[gtk_side_pick(G_N_ELEMENTS(ANSWERS))];
    if (gtk_side_pick(4) != 0) {
        if (g_str_has_prefix(p.prompt, "Tags")) answer = TAGS[gtk_side_pick(G_N_ELEMENTS(TAGS))];
        else if (g_str_has_prefix(p.prompt, "Link")) answer = LINKS[gtk_side_pick(G_N_ELEMENTS(LINKS))];
        else if (g_str_has_prefix(p.prompt, "Regexp")) answer = REGEXPS[gtk_side_pick(G_N_ELEMENTS(REGEXPS))];
        else if (!g_str_has_prefix(p.prompt, "Description")) answer = DATES[gtk_side_pick(G_N_ELEMENTS(DATES))];
    }
    g_string_append_printf(s, " answer '%s' to '%s'", answer, p.prompt);
    p.cb(p.tab, answer, p.data);
    g_free(p.data);
    g_free(p.prompt);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    side_dir = g_strdup_printf("%s/files%d", gtk_side_dir, gtk_side_me); /* side%d is the output */
    app = g_new0(AppData, 1);
    for (guint round = 0; round < rounds; round++) {
        gtk_side_remove_tree(side_dir);
        gchar* sub = g_build_filename(side_dir, "sub", NULL);
        g_mkdir_with_parents(sub, 0700);
        g_free(sub);
        gchar* f = g_build_filename(side_dir, "other.org", NULL);
        g_file_set_contents(f, "* Head\n", -1, NULL);
        g_free(f);
        f = g_build_filename(side_dir, "notes.txt", NULL);
        g_file_set_contents(f, "text\n", -1, NULL);
        g_free(f);
        f = g_build_filename(side_dir, "pic.png", NULL);
        g_file_set_contents(f, "\x89PNG\r\n\x1a\n\0\0\0\rIHDR", 16, NULL);
        g_free(f);

        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 400, 300);
        app->window = GTK_WINDOW(win);
        memset(&tab, 0, sizeof tab);
        memset(&st, 0, sizeof st);
        tab.app = app;
        const gchar* name = gtk_side_pick(2) ? "notes.org" : NAMES[gtk_side_pick(G_N_ELEMENTS(NAMES))];
        tab.name = g_strdup(name);
        tab.path = name != NULL && gtk_side_pick(4) != 0 ? g_build_filename(side_dir, name, NULL) : NULL;
        tab.text_mode = gtk_side_pick(6) == 0;
        tab.mode = random_mode();
        tab.mode_state = &st;
        st.tab = &tab;
        st.np_status_label = gtk_label_new("");
        g_object_ref_sink(st.np_status_label);
        tab.buffer = gtk_text_buffer_new(NULL);
        GString* text = g_string_new(NULL);
        gint n = gtk_side_pick(18);
        for (gint i = 0; i < n; i++) {
            if (i > 0) g_string_append_c(text, '\n');
            g_string_append(text, LINES[gtk_side_pick(G_N_ELEMENTS(LINES))]);
        }
        gtk_text_buffer_set_text(tab.buffer, text->str, -1);
        g_string_free(text, TRUE);
        tab.view = gtk_text_view_new_with_buffer(tab.buffer);
        GtkWidget* sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), tab.view);
        gtk_window_set_child(GTK_WINDOW(win), sw);
        gtk_window_present(GTK_WINDOW(win));
        move_cursor();
        CALL(orgmode_editor_init)(&tab);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "round %u name %s path %d text_mode %d mode %d", round, name != NULL ? name : "-",
                               tab.path != NULL, tab.text_mode, tab.mode);
        state_dump(s);
        gtk_side_record("start", s->str);
        g_string_truncate(s, 0);
        gint steps = 5 + gtk_side_pick(25);
        for (gint step = 0; step < steps; step++) {
            inserting = gtk_side_pick(2);
            st.emacs_universal_arg = gtk_side_pick(3) == 0;
            gint what = gtk_side_pick(32);
            g_string_append_printf(s, "step %d inserting %d:", what, inserting);
            if (what <= 7) {
                /* a key; at times a C-c chord first */
                guint keyval;
                GdkModifierType mods = 0;
                if (st.org_prefix != ORG_PREFIX_NONE || gtk_side_pick(4) == 0) {
                    keyval = KEYS2[gtk_side_pick(G_N_ELEMENTS(KEYS2))];
                    if (gtk_side_pick(3) == 0) mods |= GDK_CONTROL_MASK;
                } else {
                    keyval = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    if (gtk_side_pick(2)) mods |= GDK_ALT_MASK;
                    if (gtk_side_pick(2)) mods |= GDK_SHIFT_MASK;
                    if (gtk_side_pick(3) == 0) mods |= GDK_CONTROL_MASK;
                }
                gint odd = gtk_side_pick(25);
                if (odd == 0) st.emacs_prefix = EMACS_PREFIX_CTRL_X;
                if (odd == 1) tab.mode_state = NULL;
                gboolean r = CALL(orgmode_editor_handle_key)(app, &tab, keyval, mods);
                st.emacs_prefix = EMACS_PREFIX_NONE;
                tab.mode_state = &st;
                g_string_append_printf(s, " key %s mods %d odd %d -> %d", gdk_keyval_name(keyval), mods, odd, r);
            } else if (what == 8) {
                guint keyval = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = gtk_side_pick(4) == 0 ? 0 : GDK_ALT_MASK;
                if (gtk_side_pick(3) == 0) mods |= GDK_CONTROL_MASK;
                gint odd = gtk_side_pick(10);
                if (odd == 0) tab.mode_state = NULL;
                if (odd == 1) st.org_prefix = ORG_PREFIX_C_C;
                gboolean r = CALL(orgmode_editor_claims_key)(odd == 2 ? NULL : &tab, keyval, mods);
                tab.mode_state = &st;
                g_string_append_printf(s, " claims %s %d odd %d -> %d", gdk_keyval_name(keyval), mods, odd, r);
            } else if (what <= 10) {
                const gchar* cmd = COMMANDS[gtk_side_pick(G_N_ELEMENTS(COMMANDS))];
                gboolean r = CALL(orgmode_editor_command)(&tab, cmd);
                g_string_append_printf(s, " command %s -> %d", cmd != NULL ? cmd : "(null)", r);
            } else if (what == 11) {
                GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
                g_ptr_array_add(names, g_strdup("first"));
                CALL(orgmode_editor_add_command_names)(gtk_side_pick(8) == 0 ? NULL : &tab, names);
                g_string_append_printf(s, " names %u:", names->len);
                for (guint i = 0; i < names->len; i++) {
                    g_string_append_printf(s, " %s", (const gchar*)g_ptr_array_index(names, i));
                }
                g_ptr_array_unref(names);
            } else if (what == 12) {
                CALL(orgmode_editor_reset_visibility)(&tab);
                g_string_append(s, " reset");
            } else if (what == 13) {
                gint odd = gtk_side_pick(5);
                g_string_append_printf(s, " is_org %d", CALL(orgmode_editor_is_org)(odd == 0 ? NULL : &tab));
            } else if (what <= 15) {
                move_cursor();
                g_string_append(s, " moved");
            } else if (what == 16) {
                /* text typed or deleted at the cursor */
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_mark(tab.buffer, &it, gtk_text_buffer_get_insert(tab.buffer));
                if (gtk_side_pick(3) == 0) {
                    GtkTextIter e = it;
                    gtk_text_iter_forward_chars(&e, 1 + gtk_side_pick(4));
                    gtk_text_buffer_delete(tab.buffer, &it, &e);
                    g_string_append(s, " deleted");
                } else {
                    const gchar* t = TYPED[gtk_side_pick(G_N_ELEMENTS(TYPED))];
                    gtk_text_buffer_insert(tab.buffer, &it, t, -1);
                    g_string_append_printf(s, " typed '%s'", t);
                }
            } else if (what == 17) {
                gint c = gtk_side_pick(3);
                if (c == 0) tab.mode = random_mode();
                if (c == 1) tab.text_mode = !tab.text_mode;
                if (c == 2) {
                    g_free(tab.name);
                    const gchar* nm = NAMES[gtk_side_pick(G_N_ELEMENTS(NAMES))];
                    tab.name = g_strdup(nm);
                }
                g_string_append_printf(s, " changed %d: mode %d text_mode %d name %s", c, tab.mode, tab.text_mode,
                                       tab.name != NULL ? tab.name : "-");
            } else if (what <= 21) {
                /* a C-c chord: C-c, then its keys while a prefix is on */
                gboolean r = CALL(orgmode_editor_handle_key)(app, &tab, GDK_KEY_c, GDK_CONTROL_MASK);
                g_string_append_printf(s, " C-c -> %d", r);
                for (gint i = 0; i < 3 && (i == 0 || st.org_prefix != ORG_PREFIX_NONE); i++) {
                    guint keyval = KEYS2[gtk_side_pick(G_N_ELEMENTS(KEYS2))];
                    GdkModifierType mods = gtk_side_pick(3) == 0 ? GDK_CONTROL_MASK : 0;
                    r = CALL(orgmode_editor_handle_key)(app, &tab, keyval, mods);
                    g_string_append_printf(s, " %s%s -> %d", mods ? "C-" : "", gdk_keyval_name(keyval), r);
                }
            } else if (what <= 23) {
                /* a link opened */
                GtkTextIter a, ms, me;
                gtk_text_buffer_get_start_iter(tab.buffer, &a);
                gint skip = gtk_side_pick(3);
                while (gtk_text_iter_forward_search(&a, "[[", 0, &ms, &me, NULL)) {
                    GtkTextIter it = ms;
                    gtk_text_iter_forward_chars(&it, gtk_side_pick(8));
                    gtk_text_buffer_place_cursor(tab.buffer, &it);
                    if (skip-- <= 0) break;
                    a = me;
                }
                gboolean r = CALL(orgmode_editor_command)(&tab, "org-open-at-point");
                g_string_append_printf(s, " open link -> %d", r);
            } else if (what <= 25) {
                /* TAB on a heading, a drawer or a block, one to three times */
                GtkTextIter a, ms, me;
                gtk_text_buffer_get_start_iter(tab.buffer, &a);
                static const gchar* const STARTS[] = {"*", ":PROPERTIES:", ":LOGBOOK:", "#+begin"};
                const gchar* needle = STARTS[gtk_side_pick(G_N_ELEMENTS(STARTS))];
                gint skip = gtk_side_pick(4);
                while (gtk_text_iter_forward_search(&a, needle, 0, &ms, &me, NULL)) {
                    gtk_text_buffer_place_cursor(tab.buffer, &ms);
                    if (skip-- <= 0) break;
                    a = me;
                }
                gint times = 1 + gtk_side_pick(3);
                for (gint i = 0; i < times; i++) {
                    gboolean r = CALL(orgmode_editor_handle_key)(app, &tab, GDK_KEY_Tab, 0);
                    g_string_append_printf(s, " tab -> %d", r);
                }
            } else if (what <= 29) {
                /* a combo, the cursor often placed on something first */
                if (gtk_side_pick(2)) move_cursor();
                Combo c = COMBOS[gtk_side_pick(G_N_ELEMENTS(COMBOS))];
                gboolean r = CALL(orgmode_editor_handle_key)(app, &tab, c.keyval, c.mods);
                g_string_append_printf(s, " combo %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
            } else {
                answer_prompt(s);
            }
            state_dump(s);
            gchar* label = g_strdup_printf("round %u step %d", round, step);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        g_free(prompt.data);
        g_free(prompt.prompt);
        prompt = (Prompt){0};
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 2);
        /* the buffer keeps its handlers on &tab: let it go with the tab's round */
        g_signal_handlers_disconnect_matched(tab.buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &tab);
        g_object_unref(tab.buffer);
        g_clear_object(&st.np_status_label);
        g_free(tab.name);
        g_free(tab.path);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_org", run);
}
