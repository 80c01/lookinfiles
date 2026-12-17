/* Differential test of code_edits: the C of HEAD (c_ prefix) and the Rust
 * port, side by side on the same random sequences.
 *
 * Three files in a temporary folder (random text, accents), some open in
 * tabs whose buffers differ from the disk, one sometimes missing or a
 * folder. Steps: code_edits_line() on any line (also out of range);
 * code_edits_apply_buffer() of random edits (lines and columns in and out
 * of range, ends before starts, UTF-8 or UTF-16 columns, empty and NULL
 * texts); code_edits_apply() of a workspace edit over open and closed
 * files (also NULL paths, no edits, a file twice), its done waited for.
 * On non-ASCII buffers, edits that would abort GTK in both (a column inside
 * a character, overlaps, lines out of the buffer) are left out. Compared after each step: the results, done's counts, every buffer and
 * file.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_edits.h"
#include "code/lsp_protocol.h"
#include "gtk_side.h"

gchar* c_code_edits_line(GtkTextBuffer* buf, gint line);
guint c_code_edits_apply_buffer(GtkTextBuffer* buf, const GPtrArray* edits, gboolean utf8);
void c_code_edits_apply(AppData* app, const LspWorkspaceEdit* edit, gboolean utf8, CodeEditsDoneFunc done,
                        gpointer data);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define N_FILES 3
static gchar* dir;
static gchar* paths[N_FILES];
static EditorTab* tabs[N_FILES];
static GString* done_log;
static gint done_calls;

static const gchar* const TEXTS[] = {
    "int a;\nint b;\n",
    "héllo wörld\n𝄞 clef\n\nlast",
    "",
    "one line no newline",
    "\n\n\n",
    "x = 1\r\ny = 2\r\n",
};
static const gchar* const NEW_TEXTS[] = {NULL, "", "X", "two\nlines", "é", "\n", "𝄞", "tail\n"};

static void on_done(AppData* app, guint edits, guint files, guint failed, gpointer data) {
    (void)app;
    done_calls++;
    g_string_append_printf(done_log, "[done %s: %u edits %u files %u failed]", (const gchar*)data, edits, files, failed);
}

static gboolean is_ascii(const gchar* t) {
    for (; t != NULL && *t != 0; t++) {
        if ((guchar)*t >= 0x80) return FALSE;
    }
    return TRUE;
}

/* A buffer position of an edit end as code_edits_apply_buffer() finds it:
 * line clamped, byte column from the line's text, clamped to its end;
 * FALSE when the column falls inside a character */
static gboolean edit_pos(GtkTextBuffer* buf, gint line, gint col, gboolean utf8, gint* out_line, gint* out_index) {
    gint lines = gtk_text_buffer_get_line_count(buf);
    GtkTextIter it, eol;
    gtk_text_buffer_get_iter_at_line(buf, &it, CLAMP(line, 0, lines - 1));
    eol = it;
    if (!gtk_text_iter_ends_line(&eol)) gtk_text_iter_forward_to_line_end(&eol);
    gchar* text = line >= 0 && line < lines ? gtk_text_iter_get_slice(&it, &eol) : g_strdup("");
    gint b = lsp_column_to_byte(text, -1, col, utf8);
    /* Lines out of the buffer sort apart from where they land: left out too */
    gboolean ok = line >= 0 && line < lines && (b < 0 || b >= (gint)strlen(text) || ((guchar)text[b] & 0xC0) != 0x80);
    g_free(text);
    *out_line = CLAMP(line, 0, lines - 1);
    *out_index = CLAMP(b, 0, gtk_text_iter_get_line_index(&eol));
    return ok;
}

/* code_edits_apply_buffer() aborts GTK (C bug) when a column falls inside a
 * character, or when overlapping edits (not valid LSP) put one inside a
 * character another inserted: on non-ASCII text such edits are left out */
static void make_safe(GtkTextBuffer* buf, GPtrArray* edits, gboolean utf8) {
    if (buf == NULL || edits == NULL) return;
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* all = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
    gboolean ascii = is_ascii(all);
    g_free(all);
    for (guint i = 0; ascii && i < edits->len; i++) ascii = is_ascii(((LspTextEdit*)g_ptr_array_index(edits, i))->new_text);
    if (ascii) return;
    gint64* spans = g_new(gint64, 2 * edits->len + 2);
    guint kept = 0;
    for (guint i = 0; i < edits->len;) {
        const LspTextEdit* e = g_ptr_array_index(edits, i);
        gint sl, si, el, ei;
        gboolean ok = edit_pos(buf, e->start_line, e->start_col, utf8, &sl, &si);
        ok = edit_pos(buf, e->end_line, e->end_col, utf8, &el, &ei) && ok;
        gint64 from = (gint64)sl << 32 | si, to = (gint64)el << 32 | ei;
        if (from > to) {
            gint64 t = from;
            from = to;
            to = t;
        }
        for (guint k = 0; ok && k < kept; k++) {
            if (from < spans[2 * k + 1] && spans[2 * k] < to) ok = FALSE; /* overlap */
            if (from == spans[2 * k] || to == spans[2 * k + 1]) ok = FALSE; /* same place: order unknown */
        }
        if (!ok) {
            g_ptr_array_remove_index(edits, i);
            continue;
        }
        spans[2 * kept] = from;
        spans[2 * kept + 1] = to;
        kept++;
        i++;
    }
    g_free(spans);
}

static GPtrArray* random_edits(gint max) {
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
    gint n = gtk_side_pick(max + 1);
    for (gint i = 0; i < n; i++) {
        LspTextEdit* e = g_new0(LspTextEdit, 1);
        e->start_line = gtk_side_pick(6) - 1;
        e->start_col = gtk_side_pick(8) - (gtk_side_pick(10) == 0 ? 2 : 0);
        e->end_line = gtk_side_pick(3) == 0 ? gtk_side_pick(6) - 1 : e->start_line;
        e->end_col = gtk_side_pick(3) == 0 ? e->start_col : gtk_side_pick(14);
        e->new_text = g_strdup(GTK_SIDE_SOME(NEW_TEXTS));
        g_ptr_array_add(out, e);
    }
    return out;
}

static void describe_edits(GString* s, const GPtrArray* edits) {
    for (guint i = 0; edits != NULL && i < edits->len; i++) {
        const LspTextEdit* e = g_ptr_array_index(edits, i);
        g_string_append_printf(s, " %d:%d-%d:%d '%s'", e->start_line, e->start_col, e->end_line, e->end_col,
                               e->new_text != NULL ? e->new_text : "(null)");
    }
}

static void dump_all(GString* s) {
    for (gint i = 0; i < N_FILES; i++) {
        if (tabs[i] != NULL) {
            GtkTextIter a, b;
            gtk_text_buffer_get_bounds(tabs[i]->buffer, &a, &b);
            gchar* t = gtk_text_buffer_get_text(tabs[i]->buffer, &a, &b, TRUE);
            g_string_append_printf(s, "tab %d: '%s' can undo %d\n", i, t, gtk_text_buffer_get_can_undo(tabs[i]->buffer));
            g_free(t);
        }
        gchar* content = NULL;
        if (g_file_get_contents(paths[i], &content, NULL, NULL)) {
            g_string_append_printf(s, "file %d: '%s'\n", i, content);
            g_free(content);
        } else {
            g_string_append_printf(s, "file %d: none\n", i);
        }
    }
}

static void remove_tree(const gchar* path) {
    if (g_file_test(path, G_FILE_TEST_IS_DIR)) {
        GDir* d = g_dir_open(path, 0, NULL);
        const gchar* name;
        while (d != NULL && (name = g_dir_read_name(d)) != NULL) {
            gchar* child = g_build_filename(path, name, NULL);
            remove_tree(child);
            g_free(child);
        }
        if (d != NULL) g_dir_close(d);
        g_rmdir(path);
    } else {
        g_remove(path);
    }
}

static void run(guint rounds) {
    done_log = g_string_new(NULL);
    dir = g_dir_make_tmp("edits-XXXXXX", NULL);
    for (gint i = 0; i < N_FILES; i++) paths[i] = g_strdup_printf("%s/f%d.txt", dir, i);
    AppData* app = g_new0(AppData, 1);
    for (guint round = 0; round < rounds; round++) {
        g_list_free(app->editors);
        app->editors = NULL;
        for (gint i = 0; i < N_FILES; i++) {
            remove_tree(paths[i]);
            gint kind = gtk_side_pick(8);
            if (kind == 0) {
                /* missing */
            } else if (kind == 1) {
                g_mkdir(paths[i], 0755);
            } else {
                g_file_set_contents(paths[i], GTK_SIDE_SOME(TEXTS), -1, NULL);
            }
            if (tabs[i] != NULL) {
                g_object_unref(tabs[i]->buffer);
                g_free(tabs[i]->path);
                g_free(tabs[i]);
                tabs[i] = NULL;
            }
            if (gtk_side_pick(3) == 0) {
                tabs[i] = g_new0(EditorTab, 1);
                /* the same file by another spelling, sometimes */
                tabs[i]->path = gtk_side_pick(4) == 0 ? g_strdup_printf("%s/./f%d.txt", dir, i) : g_strdup(paths[i]);
                tabs[i]->buffer = gtk_text_buffer_new(NULL);
                gtk_text_buffer_set_enable_undo(tabs[i]->buffer, TRUE);
                gtk_text_buffer_set_text(tabs[i]->buffer, GTK_SIDE_SOME(TEXTS), -1);
                app->editors = g_list_append(app->editors, tabs[i]);
            }
        }
        GString* s = g_string_new(NULL);
        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            g_string_truncate(done_log, 0);
            gint what = gtk_side_pick(4);
            if (what == 0) {
                GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
                gtk_text_buffer_set_text(buf, GTK_SIDE_SOME(TEXTS), -1);
                gint line = gtk_side_pick(7) - 2;
                gchar* t = CALL(code_edits_line)(buf, line);
                g_string_append_printf(s, "line %d: '%s'", line, t);
                g_free(t);
                g_object_unref(buf);
            } else if (what == 1) {
                GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
                gtk_text_buffer_set_enable_undo(buf, TRUE);
                gtk_text_buffer_set_text(buf, GTK_SIDE_SOME(TEXTS), -1);
                GPtrArray* edits = gtk_side_pick(10) == 0 ? NULL : random_edits(4);
                gboolean utf8 = gtk_side_pick(2);
                make_safe(buf, edits, utf8);
                g_string_append_printf(s, "buffer utf8 %d:", utf8);
                describe_edits(s, edits);
                guint n = CALL(code_edits_apply_buffer)(gtk_side_pick(15) == 0 ? NULL : buf, edits, utf8);
                GtkTextIter a, b;
                gtk_text_buffer_get_bounds(buf, &a, &b);
                gchar* t = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
                g_string_append_printf(s, "\n-> %u '%s' can undo %d", n, t, gtk_text_buffer_get_can_undo(buf));
                if (gtk_text_buffer_get_can_undo(buf)) { /* one user action: one undo back */
                    gtk_text_buffer_undo(buf);
                    g_free(t);
                    gtk_text_buffer_get_bounds(buf, &a, &b);
                    t = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
                    g_string_append_printf(s, " undone '%s'", t);
                }
                g_free(t);
                if (edits != NULL) g_ptr_array_unref(edits);
                g_object_unref(buf);
            } else {
                LspWorkspaceEdit* e = gtk_side_pick(15) == 0 ? NULL : g_new0(LspWorkspaceEdit, 1);
                if (e != NULL && gtk_side_pick(10) != 0) {
                    e->files = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_file_edits_free);
                    gint n = gtk_side_pick(5);
                    for (gint k = 0; k < n; k++) {
                        LspFileEdits* fe = g_new0(LspFileEdits, 1);
                        gint f = gtk_side_pick(N_FILES + 1);
                        fe->path = f < N_FILES ? g_strdup(paths[f]) : gtk_side_pick(2) ? NULL : g_strdup("/nonexistent/x");
                        fe->edits = gtk_side_pick(8) == 0 ? NULL : random_edits(3);
                        g_ptr_array_add(e->files, fe);
                        g_string_append_printf(s, "file %d:", f);
                        describe_edits(s, fe->edits);
                        g_string_append_c(s, '\n');
                    }
                }
                gboolean utf8 = gtk_side_pick(2);
                for (guint k = 0; e != NULL && e->files != NULL && k < e->files->len; k++) {
                    LspFileEdits* fe = g_ptr_array_index(e->files, k);
                    for (gint f = 0; f < N_FILES; f++) {
                        if (fe->path != NULL && tabs[f] != NULL && g_strcmp0(fe->path, paths[f]) == 0) {
                            make_safe(tabs[f]->buffer, fe->edits, utf8);
                        }
                    }
                }
                gboolean with_done = gtk_side_pick(6) != 0;
                /* Files to write on the worker: done is needed to know when it
                 * ends (writes can take seconds on a loaded disk) */
                for (guint k = 0; e != NULL && e->files != NULL && k < e->files->len; k++) {
                    LspFileEdits* fe = g_ptr_array_index(e->files, k);
                    if (fe->path == NULL || fe->edits == NULL || fe->edits->len == 0) continue;
                    gboolean open = FALSE;
                    for (gint f = 0; f < N_FILES; f++) open = open || (tabs[f] != NULL && g_strcmp0(fe->path, paths[f]) == 0);
                    if (!open) with_done = TRUE;
                }
                g_string_append_printf(s, "apply utf8 %d done %d", utf8, with_done);
                done_calls = 0;
                CALL(code_edits_apply)(app, e, utf8, with_done ? on_done : NULL, "data");
                g_string_append_printf(s, " (done at once %d)", done_calls);
                /* the worker: done comes later */
                for (gint t = 0; t < 6000 && with_done && done_calls == 0; t++) gtk_side_wait(NULL, 5);
                gtk_side_wait(NULL, 20);
                lsp_workspace_edit_free(e);
            }
            g_string_append_printf(s, "\n%s\n", done_log->str);
            dump_all(s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
    }
    remove_tree(dir);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_edits", run);
}
