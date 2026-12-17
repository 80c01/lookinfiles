/* Differential test of orgmode (tools/rust_difftest.sh src/org/orgmode.c),
 * on the frame of gtk_side.h.
 *
 * Once per side: the GtkSourceView language spec installed (absent, older,
 * then current: its file compared, and whether the current one is written
 * again), in a data folder of the side's own.
 * Each round: a random Org document (headings with TODO keywords of the
 * file's #+TODO line or the default ones, priorities, statistics cookies,
 * lists with checkboxes, nested items, links to files that do not exist,
 * planning lines, blocks, tables) written to the side's Org file, shown in
 * the preview's text view (render_orgmode_to_buffer() with the fold state
 * of org_fold, cleared one round in 3, as a preview or not, or NULL text /
 * buffer over an earlier text), sometimes with the preview raw or showing
 * another file or none; then random actions, mostly on a line of the
 * preview's line maps: a click (often on the TODO badge after the fold
 * arrow), a key with the cursor on the line (Tab, Shift+Tab, ISO_Left_Tab,
 * t, Space, Return, another key, often the line's own: t on a heading,
 * Space or Return on a checkbox; with Shift, Ctrl, Alt or nothing),
 * orgmode_cycle_todo_at_line() / orgmode_toggle_checkbox_at_line() on its
 * file line or any (and a missing file), orgmode_heading_level().
 * Compared: the buffer's text in runs of tags with its objects, the Org
 * tags with every property they set (once per round, after a palette
 * change now and then), what each call returned, the Org file after it,
 * the fold state, the events emitted, every message logged (GTK's
 * per-frame debug message dropped). Links with "://" are left out: they
 * would launch a browser.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "org/orgmode.h"
#include "org/org_fold.h"
#include "org/org_render.h"
#include "core/app_events.h"
#include "preview/preview_state.h"
#include "theme/palette.h"
#include "gtk_side.h"
#include "text_dump.h"

#include <utime.h>

void c_ensure_orgmode_tags(GtkTextBuffer* buffer);
void c_orgmode_show(GtkTextBuffer* buffer, GtkTextView* view, const MdOut* out, GPtrArray* line_maps);
void c_render_orgmode_to_buffer(GtkTextBuffer* buffer, GtkTextView* view, const gchar* org_text, const gchar* doc_path,
                                gboolean is_preview, const gchar* file_name, gint64 total_size,
                                GHashTable* folded_lines, gint global_fold);
gboolean c_orgmode_handle_click(AppData* app, gdouble x, gdouble y);
gboolean c_orgmode_handle_viewer_key(AppData* app, guint keyval, GdkModifierType state);
gint c_orgmode_heading_level(const gchar* line);
gboolean c_orgmode_cycle_todo_at_line(const gchar* file_path, gint file_line);
gboolean c_orgmode_toggle_checkbox_at_line(const gchar* file_path, gint file_line);
void c_orgmode_install_gtksourceview_spec(void);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gint stale;

static void on_stale(AppData* app) {
    (void)app;
    stale++;
}

static const gchar* const HEADS[] = {"* ", "** ", "*** ", "* TODO ", "** DONE ", "* NEXT ", "* WAITING ",
                                     "* CANCELLED ", "* RUNNING ", "** TODO [#A] ", "* START ", "* FIN ",
                                     "* TODO [1/2] ", "* [0%] ", "*bold* ", "** WAITING ", "* WAITING [#B] "};
static const gchar* const BODY[] = {"Title", "task *bold*", "/it/ and =code=", "[[notes.org][Notes]]",
                                    "[[missing.png][Pic]]", "<2026-10-28 Wed>", "x :tag:", "é ü", ""};
static const gchar* const ITEMS[] = {"- [ ] a", "- [X] b", "  - [ ] nested", "  - [x] nested done", "- [-] part",
                                     "1. [ ] num", "- plain item", "+ [ ] plus", "- [ ] cookie [0/2]",
                                     "- [ ] cookie [%]"};
static const gchar* const OTHER[] = {"#+TODO: START | FIN", "#+TITLE: Doc", "SCHEDULED: <2026-10-28 Wed>",
                                     ":PROPERTIES:", ":END:", "#+BEGIN_SRC c", "x = 1;", "#+END_SRC", "| a | b |",
                                     "text line", "", "#+STARTUP: logdone"};

static gchar* random_org(void) {
    GString* h = g_string_new(NULL);
    gint lines = gtk_side_pick(16);
    for (gint i = 0; i < lines; i++) {
        if (i > 0) g_string_append_c(h, '\n');
        gint k = gtk_side_pick(3);
        if (k == 0) {
            g_string_append(h, GTK_SIDE_SOME(HEADS));
            g_string_append(h, GTK_SIDE_SOME(BODY));
        } else if (k == 1) {
            g_string_append(h, GTK_SIDE_SOME(ITEMS));
        } else {
            g_string_append(h, GTK_SIDE_SOME(OTHER));
        }
    }
    if (gtk_side_pick(3) == 0) g_string_append_c(h, '\n');
    return g_string_free(h, FALSE);
}

/* GTK's per-frame debug message: not the module's */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

/* A line info of the preview (its maps), NULL if none */
static const OrgLineInfo* some_info(GtkTextBuffer* buffer) {
    GPtrArray* maps = g_object_get_data(G_OBJECT(buffer), "org_line_maps");
    if (maps == NULL || maps->len == 0) return NULL;
    return g_ptr_array_index(maps, gtk_side_pick(maps->len));
}

static void dump_spec(GString* s, const gchar* file) {
    gchar* text = NULL;
    gsize len = 0;
    if (g_file_get_contents(file, &text, &len, NULL)) {
        gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_SHA256, (const guchar*)text, len);
        g_string_append_printf(s, "spec %" G_GSIZE_FORMAT " %s\n", len, sum);
        g_free(sum);
        g_free(text);
    } else {
        g_string_append(s, "spec none\n");
    }
}

static void dump_tags(GString* s, GtkTextBuffer* buffer) {
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buffer);
    static const gchar* const NAMES[] = {
        "org_title", "org_meta", "org_banner", "org_h1", "org_h2", "org_h3", "org_h4", "org_h5", "org_h6",
        "org_todo", "org_done", "org_next", "org_running", "org_waiting", "org_cancelled", "org_done_text",
        "org_prio_a", "org_prio_b", "org_prio_c", "org_tag", "org_deadline_label", "org_scheduled_label",
        "org_closed_label", "org_timestamp", "org_inactive_ts", "org_drawer", "org_src_block", "org_src_header",
        "org_quote", "org_table", "org_table_hdr", "org_checkbox_checked", "org_checkbox_unchecked",
        "org_checkbox_partial", "org_cookie", "org_fold_cookie", "org_bold", "org_italic", "org_underline",
        "org_code", "org_strike", "org_link"};
    for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        GtkTextTag* tag = gtk_text_tag_table_lookup(table, NAMES[i]);
        if (tag == NULL) {
            g_string_append_printf(s, "tag %s missing\n", NAMES[i]);
        } else {
            text_dump_tag(s, tag);
        }
    }
    g_string_append_printf(s, "tags %d\n", gtk_text_tag_table_get_size(table));
}

static void dump_file(GString* s, const gchar* path) {
    gchar* text = NULL;
    if (g_file_get_contents(path, &text, NULL, NULL)) {
        /* CLOSED: stamps carry the time of the run */
        GRegex* re = g_regex_new("\\[\\d{4}-\\d\\d-\\d\\d [^\\]]*\\]", 0, 0, NULL);
        gchar* clean = g_regex_replace_literal(re, text, -1, 0, "[NOW]", 0, NULL);
        g_regex_unref(re);
        g_string_append_printf(s, "file[%s]\n", clean);
        g_free(clean);
        g_free(text);
    } else {
        g_string_append(s, "file none\n");
    }
}

static void render(AppData* app, GtkTextView* view, const gchar* text, const gchar* path, GString* s) {
    gint global = 0;
    GHashTable* folded = org_fold_state(app, &global);
    gboolean preview = gtk_side_pick(4) == 0;
    gint64 size = (gint64)gtk_side_pick(100000);
    gboolean no_view = gtk_side_pick(8) == 0;
    gtk_text_buffer_set_text(app->buffer, "shown before\n", -1);
    if (gtk_side_pick(20) == 0) {
        CALL(render_orgmode_to_buffer)(NULL, view, text, path, preview, "doc.org", size, folded, global);
        g_string_append(s, "render NULL buffer\n");
    } else {
        CALL(render_orgmode_to_buffer)(app->buffer, no_view ? NULL : view, gtk_side_pick(12) == 0 ? NULL : text, path,
                                       preview, "doc.org", size, folded, global);
    }
    g_string_append_printf(s, "rendered preview %d view %d global %d\n", preview, !no_view, global);
    text_dump_text(s, app->buffer);
}

static void run(guint rounds) {
    /* the spec in a data folder of this side's own */
    gchar* data = g_build_filename(gtk_side_dir, C ? "data_c" : "data_rust", NULL);
    g_mkdir_with_parents(data, 0700);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    gchar* spec = g_build_filename(g_get_user_data_dir(), "gtksourceview-5", "language-specs", "org.lang", NULL);
    gchar* dir = g_dir_make_tmp("diff_orgmode_XXXXXX", NULL);
    gchar* path = g_build_filename(dir, "doc.org", NULL);
    {
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "own data dir %d\n", g_str_has_prefix(spec, data));
        if (g_str_has_prefix(spec, data)) {
            dump_spec(s, spec);
            CALL(orgmode_install_gtksourceview_spec)();
            dump_spec(s, spec);
            g_file_set_contents(spec, "<old/>", -1, NULL);
            CALL(orgmode_install_gtksourceview_spec)();
            dump_spec(s, spec);
            /* the current spec is not written again */
            struct utimbuf old = {1000000, 1000000};
            utime(spec, &old);
            CALL(orgmode_install_gtksourceview_spec)();
            dump_spec(s, spec);
            GStatBuf st;
            g_stat(spec, &st);
            g_string_append_printf(s, "rewritten %d\n", st.st_mtime != 1000000);
        }
        gtk_side_record("spec", s->str);
        g_string_free(s, TRUE);
    }

    AppData* app = g_new0(AppData, 1);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
    gtk_text_view_set_editable(view, FALSE);
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), GTK_WIDGET(view));
    GtkWidget* win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(win), sw);
    gtk_window_set_default_size(GTK_WINDOW(win), 600, 800);
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app->text_view = GTK_WIDGET(view);
    app->buffer = gtk_text_view_get_buffer(view);

    for (guint round = 0; round < rounds; round++) {
        GString* s = g_string_new(NULL);
        stale = 0;
        gchar* text = random_org();
        g_file_set_contents(path, text, -1, NULL);
        gint where = gtk_side_pick(10);
        preview_state_set_file(app, where == 0 ? NULL : path, where == 0 ? NULL : where == 1 ? "doc.md" : "doc.org");
        preview_state_set_raw(app, gtk_side_pick(5) == 0);
        if (gtk_side_pick(5) == 0) palette_reset();
        if (gtk_side_pick(3) == 0) org_fold_free(app);
        g_string_append_printf(s, "org[%s] where %d raw %d\n", text, where, preview_state_raw(app));
        render(app, view, text, path, s);
        if (gtk_side_pick(6) == 0) {
            /* no text: the buffer keeps what it shows */
            CALL(render_orgmode_to_buffer)(app->buffer, view, NULL, path, FALSE, "doc.org", 0, NULL, 0);
            g_string_append(s, "NULL text\n");
            text_dump_text(s, app->buffer);
        }
        dump_tags(s, app->buffer);
        gtk_side_settle(win);
        gint steps = 2 + gtk_side_pick(8);
        for (gint k = 0; k < steps; k++) {
            gint lines = gtk_text_buffer_get_line_count(app->buffer);
            gint line = gtk_side_pick(lines + 2) - 1;
            /* mostly a line the preview knows (heading, item, text) */
            const OrgLineInfo* known = gtk_side_pick(3) > 0 ? some_info(app->buffer) : NULL;
            if (known != NULL) line = known->buffer_line;
            gint step = gtk_side_pick(12);
            gboolean r = FALSE;
            if (step <= 3) {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_line(app->buffer, &it, MAX(line, 0));
                gint chars = gtk_text_iter_get_chars_in_line(&it);
                /* often on the TODO badge after the fold arrow */
                gint off = chars > 0 ? gtk_side_pick(chars) : 0;
                if (chars > 4 && gtk_side_pick(2)) off = 2 + gtk_side_pick(MIN(chars - 2, 6));
                gtk_text_iter_set_line_offset(&it, off);
                GdkRectangle rect;
                gtk_text_view_get_iter_location(view, &it, &rect);
                gdouble x = rect.x + 1, y = rect.y + rect.height / 2.0;
                if (line < 0) y = -50;
                r = CALL(orgmode_handle_click)(gtk_side_pick(20) == 0 ? NULL : app, x, y);
                g_string_append_printf(s, "click line %d off %d -> %d", line, gtk_text_iter_get_line_offset(&it), r);
            } else if (step <= 9) {
                static const guint KEYS[] = {GDK_KEY_Tab,   GDK_KEY_Tab,   GDK_KEY_ISO_Left_Tab, GDK_KEY_t, GDK_KEY_t,
                                             GDK_KEY_t,     GDK_KEY_space, GDK_KEY_space,        GDK_KEY_Return,
                                             GDK_KEY_Return, GDK_KEY_a,    GDK_KEY_T};
                static const GdkModifierType MODS[] = {0, 0, 0, GDK_SHIFT_MASK, GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_ALT_MASK};
                guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mod = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                /* often the key of the line: t on a heading, Space / Return on a checkbox */
                if (known != NULL && gtk_side_pick(2)) {
                    if (known->heading_level > 0) key = GDK_KEY_t;
                    else if (known->is_checkbox) key = gtk_side_pick(2) ? GDK_KEY_space : GDK_KEY_Return;
                }
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_line(app->buffer, &it, MAX(line, 0));
                gtk_text_buffer_place_cursor(app->buffer, &it);
                r = CALL(orgmode_handle_viewer_key)(gtk_side_pick(20) == 0 ? NULL : app, key, mod);
                g_string_append_printf(s, "key %u mod %u line %d -> %d", key, mod, line, r);
            } else if (step == 10) {
                gint fl = gtk_side_pick(18) - 1;
                const OrgLineInfo* known_fl = gtk_side_pick(3) > 0 ? some_info(app->buffer) : NULL;
                if (known_fl != NULL) fl = known_fl->file_line;
                const gchar* p = gtk_side_pick(10) == 0 ? (gtk_side_pick(2) ? NULL : "/nonexistent/x.org") : path;
                if (gtk_side_pick(2)) {
                    r = CALL(orgmode_cycle_todo_at_line)(p, fl);
                    g_string_append_printf(s, "cycle %d -> %d", fl, r);
                } else {
                    r = CALL(orgmode_toggle_checkbox_at_line)(p, fl);
                    g_string_append_printf(s, "checkbox %d -> %d", fl, r);
                }
            } else {
                static const gchar* const LINES[] = {"* a", "** b", "*** ", "***", "*", "", " * x", "******* deep", "*\tx"};
                const gchar* l = gtk_side_pick(10) == 0 ? NULL : GTK_SIDE_SOME(LINES);
                g_string_append_printf(s, "level %s -> %d", l ? l : "NULL", CALL(orgmode_heading_level)(l));
            }
            gint global = -1;
            GHashTable* folded = org_fold_state(app, &global);
            g_string_append_printf(s, " | stale %d global %d folded %u\n", stale, global,
                                   folded ? g_hash_table_size(folded) : 0);
            dump_file(s, path);
            if (r && gtk_side_pick(2)) {
                /* the preview re-rendered, as the viewer does on a stale event */
                gchar* now = NULL;
                g_file_get_contents(path, &now, NULL, NULL);
                render(app, view, now != NULL ? now : "", path, s);
                g_free(now);
                gtk_side_settle(win);
            }
        }
        drop_frame_messages();
        gchar** parts = g_strsplit(s->str, dir, -1);
        gchar* state = g_strjoinv("DIR", parts);
        g_strfreev(parts);
        gchar* l = g_strdup_printf("round %u", round);
        gtk_side_record(l, state);
        g_free(state);
        g_free(l);
        g_string_free(s, TRUE);
        g_free(text);
    }
    org_fold_free(app);
    gtk_window_destroy(GTK_WINDOW(win));
    g_unlink(path);
    g_rmdir(dir);
    g_free(path);
    g_free(dir);
    g_free(spec);
    g_free(data);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "orgmode", run);
}
