/* Differential test: old C vt_screen (c_*, git show <port>~1) vs the Rust
 * port. usage: run <count> <seed>. Random terminal sessions: screens of
 * random sizes and scrollback capacities fed random output (text in several
 * scripts and wide characters, broken UTF-8, C0 controls, ESC, CSI with
 * every final byte and odd parameters, private modes, SGR colours, OSC
 * titles ended by BEL or ST, DCS strings, charsets, cancelled sequences) in
 * random chunks, with resizes between feeds; after each feed the returned
 * changes, size, scrollback, cursor, modes, title, reply, every cell of the
 * screen and the scrollback and texts of random ranges are compared. */
#include "terminal/vt_screen.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

VtScreen* c_vt_screen_new(gint cols, gint rows, gint max_scrollback);
void c_vt_screen_free(VtScreen* s);
guint c_vt_screen_feed(VtScreen* s, const gchar* data, gsize len);
void c_vt_screen_resize(VtScreen* s, gint cols, gint rows);
gint c_vt_screen_cols(const VtScreen* s);
gint c_vt_screen_rows(const VtScreen* s);
gint c_vt_screen_scrollback(const VtScreen* s);
gint64 c_vt_screen_scrolled(const VtScreen* s);
const VtCell* c_vt_screen_line(const VtScreen* s, gint row, gint* len);
gboolean c_vt_screen_line_wrapped(const VtScreen* s, gint row);
void c_vt_screen_cursor(const VtScreen* s, gint* row, gint* col);
guint c_vt_screen_modes(const VtScreen* s);
const gchar* c_vt_screen_title(const VtScreen* s);
gchar* c_vt_screen_take_reply(VtScreen* s, gsize* len);
gchar* c_vt_screen_text(const VtScreen* s, gint row0, gint col0, gint row1, gint col1);

static gint failures;
static glong compared, feeds, cells_seen;
static GRand* rnd;

static void same(const gchar* what, GString* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 4) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        gchar* esc = g_strescape(ctx->len > 600 ? ctx->str + ctx->len - 600 : ctx->str, NULL);
        printf("DIFF %s at %zu\n  input (end): %s\n  C:    %.900s\n  Rust: %.900s\n", what, i, esc, c ? c + from : "(null)",
               r ? r + from : "(null)");
        g_free(esc);
    }
    g_free(c);
    g_free(r);
}

static gchar* state(VtScreen* s, gboolean rust) {
    GString* out = g_string_new(NULL);
    gint cols = rust ? vt_screen_cols(s) : c_vt_screen_cols(s);
    gint rows = rust ? vt_screen_rows(s) : c_vt_screen_rows(s);
    gint sb = rust ? vt_screen_scrollback(s) : c_vt_screen_scrollback(s);
    gint cy = -9, cx = -9;
    if (rust) vt_screen_cursor(s, &cy, &cx);
    else c_vt_screen_cursor(s, &cy, &cx);
    gsize rlen = 99;
    gchar* reply = rust ? vt_screen_take_reply(s, &rlen) : c_vt_screen_take_reply(s, &rlen);
    gchar* reply_esc = reply ? g_strescape(reply, NULL) : g_strdup("NULL");
    gchar* title = g_strescape(rust ? vt_screen_title(s) : c_vt_screen_title(s), NULL);
    g_string_append_printf(out, "%dx%d sb %d scrolled %" G_GINT64_FORMAT " cursor %d,%d modes %x title <%s> reply %zu <%s>\n", cols, rows, sb,
                           rust ? vt_screen_scrolled(s) : c_vt_screen_scrolled(s), cy, cx, rust ? vt_screen_modes(s) : c_vt_screen_modes(s),
                           title, rlen, reply_esc);
    g_free(reply);
    g_free(reply_esc);
    g_free(title);
    for (gint row = -sb - 1; row <= rows; row++) {
        gint len = -9;
        const VtCell* cells = rust ? vt_screen_line(s, row, &len) : c_vt_screen_line(s, row, &len);
        gboolean wrapped = rust ? vt_screen_line_wrapped(s, row) : c_vt_screen_line_wrapped(s, row);
        g_string_append_printf(out, "%d %s %d w%d:", row, cells ? "L" : "NULL", len, wrapped);
        for (gint i = 0; cells != NULL && i < len; i++) {
            const VtCell* c = &cells[i];
            cells_seen++;
            if (c->ch == 0 && c->fg == 0 && c->bg == 0 && c->attrs == 0) g_string_append_c(out, '.');
            else g_string_append_printf(out, " %x/%x/%x/%x", c->ch, c->fg, c->bg, c->attrs);
        }
        g_string_append_c(out, '\n');
    }
    /* Texts of random ranges, whole screen and scrollback too */
    for (gint k = 0; k < 4; k++) {
        gint r0 = g_rand_int_range(rnd, -sb - 2, rows + 1), r1 = g_rand_int_range(rnd, r0, rows + 2);
        gint c0 = g_rand_int_range(rnd, -2, cols + 3), c1 = g_rand_int_range(rnd, -2, cols + 3);
        if (k == 0) {
            r0 = -sb;
            r1 = rows - 1;
            c0 = 0;
            c1 = cols;
        }
        gchar* t = rust ? vt_screen_text(s, r0, c0, r1, c1) : c_vt_screen_text(s, r0, c0, r1, c1);
        g_string_append_printf(out, "text %d,%d-%d,%d <%s>\n", r0, c0, r1, c1, t);
        g_free(t);
    }
    return g_string_free(out, FALSE);
}

static const gchar* pick(const gchar* const* items, gint n) { return items[g_rand_int_range(rnd, 0, n)]; }
#define PICK(a) pick(a, G_N_ELEMENTS(a))

static void random_params(GString* s) {
    gint n = g_rand_int_range(rnd, 0, 6);
    if (g_rand_int_range(rnd, 0, 8) == 0) n = g_rand_int_range(rnd, 10, 22);
    for (gint i = 0; i < n; i++) {
        if (i > 0) g_string_append_c(s, g_rand_int_range(rnd, 0, 8) ? ';' : ':');
        switch (g_rand_int_range(rnd, 0, 8)) {
        case 0: break; /* empty */
        case 1: g_string_append_printf(s, "%d", g_rand_int_range(rnd, 0, 300)); break;
        case 2: g_string_append_printf(s, "%d", g_rand_int_range(rnd, 0, 100000000)); break;
        case 3: g_string_append(s, PICK(((const gchar* const[]){ "38", "48", "5", "2", "1049", "1047", "47", "1048", "25", "7", "6", "1", "2004", "1004", "4" }))); break;
        default: g_string_append_printf(s, "%d", g_rand_int_range(rnd, 0, 12));
        }
    }
}

static void random_chunk(GString* s) {
    static const gchar* const TEXT[] = { "hello", " world ", "été", "漢字テキスト", "😀", "á", "ｗｉｄｅ", "tab\tx", "x\r\n", "\n",
                                         "lqqk", "Привет", "​", "\xc3", "\xe6\xbc", "\xff", "\xf0\x9f", "\xc0\x80", "\xed\xa0\x80",
                                         "\xf4\x90\x80\x80", "\xc2\x85", "\x7f", "\b\b", "\a", "\x0e", "\x0f", "\x0b\x0c" };
    static const gchar FINALS[] = "ABCDEFGHJKLMPSTXZ@abdefghlmnrsucIg`=~pqtxy";
    switch (g_rand_int_range(rnd, 0, 14)) {
    case 0:
    case 1:
    case 2:
    case 3:
        for (gint n = g_rand_int_range(rnd, 1, 8); n > 0; n--) g_string_append(s, PICK(TEXT));
        break;
    case 4:
    case 5:
    case 6: { /* CSI */
        g_string_append(s, "\033[");
        if (g_rand_int_range(rnd, 0, 4) == 0) g_string_append_c(s, "?><="[g_rand_int_range(rnd, 0, 4)]);
        random_params(s);
        if (g_rand_int_range(rnd, 0, 12) == 0) g_string_append_c(s, " $!\""[g_rand_int_range(rnd, 0, 4)]);
        if (g_rand_int_range(rnd, 0, 25) == 0) g_string_append_c(s, "\x18\x1a\x07\n\x80"[g_rand_int_range(rnd, 0, 5)]);
        g_string_append_c(s, FINALS[g_rand_int_range(rnd, 0, sizeof(FINALS) - 1)]);
        break;
    }
    case 7: { /* SGR */
        g_string_append(s, "\033[");
        g_string_append(s, PICK(((const gchar* const[]){ "", "0", "1;31", "38;5;200", "48;2;10;300;-1", "38;2;1;2", "38;5", "7;4;9;2;3;5;8",
                                                         "22;23;24;25;27;28;29;39;49", "91;102", "38;9;1", "21;6", "48" })));
        g_string_append_c(s, 'm');
        break;
    }
    case 8: { /* OSC */
        g_string_append(s, "\033]");
        g_string_append(s, PICK(((const gchar* const[]){ "0;", "2;", "1;", "7;file://h/p", "0", "abc;", "02;", " 2;", "-0;", "99999999999;", "" })));
        g_string_append(s, PICK(((const gchar* const[]){ "title", "été", "", "bad\xff", "a;b", "x\x01y", "\x00z" })));
        if (g_rand_int_range(rnd, 0, 30) == 0)
            for (gint k = 0; k < 900; k++) g_string_append(s, "long");
        g_string_append(s, PICK(((const gchar* const[]){ "\a", "\033\\", "\033x", "\033\033[2J", "", "\x18" })));
        break;
    }
    case 9: /* ESC */
        g_string_append_c(s, '\033');
        g_string_append_c(s, "78DEMHc=>(0B)0*+-./#3\\PX^_Z"[g_rand_int_range(rnd, 0, 27)]);
        if (g_rand_boolean(rnd)) g_string_append_c(s, "0BA8"[g_rand_int_range(rnd, 0, 4)]);
        break;
    case 10: /* DCS / APC strings */
        g_string_append(s, PICK(((const gchar* const[]){ "\033Pq#0;2;0;0;0\033\\", "\033_Gx\a", "\033^pm\033\\", "\033Xsos\033[A" })));
        break;
    case 11: /* line drawing */
        g_string_append(s, "\033(0lqqqk\nx   x\nmqqqj\033(B\x0e~a\x0f");
        break;
    case 12: /* lines of text */
        for (gint n = g_rand_int_range(rnd, 1, 4); n > 0; n--) {
            g_string_append(s, PICK(TEXT));
            g_string_append(s, PICK(((const gchar* const[]){ "\r\n", "\n", "", "\033E", "\033D", "\033M" })));
        }
        break;
    default:
        g_string_append_c(s, (gchar)g_rand_int_range(rnd, 0, 256));
    }
}

static void feed_both(VtScreen* sc, VtScreen* sr, GString* in, GString* log) {
    g_string_append_len(log, in->str, in->len);
    feeds++;
    guint ccnt = c_vt_screen_feed(sc, in->str, in->len);
    guint rcnt = vt_screen_feed(sr, in->str, in->len);
    same("changes", log, g_strdup_printf("%u", ccnt), g_strdup_printf("%u", rcnt));
}

/* Both states, the random text ranges drawn alike */
static void compare_states(const gchar* what, GString* log, VtScreen* sc, VtScreen* sr) {
    guint32 seed = g_rand_int(rnd);
    GRand* keep = rnd;
    rnd = g_rand_new_with_seed(seed);
    gchar* stc = state(sc, FALSE);
    g_rand_free(rnd);
    rnd = g_rand_new_with_seed(seed);
    gchar* str = state(sr, TRUE);
    g_rand_free(rnd);
    rnd = keep;
    same(what, log, stc, str);
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    gint count = atoi(argv[1]);
    rnd = g_rand_new_with_seed(atoi(argv[2]));
    for (gint k = 0; k < count; k++) {
        gint cols = g_rand_int_range(rnd, 0, 4) == 0 ? g_rand_int_range(rnd, -1, 4) : g_rand_int_range(rnd, 4, 40);
        gint rows = g_rand_int_range(rnd, 0, 4) == 0 ? g_rand_int_range(rnd, -1, 4) : g_rand_int_range(rnd, 2, 16);
        gint sbcap = PICK(((const gchar* const[]){ "0", "3", "20", "1000", "-5" }))[0] == '-' ? -5 : g_rand_int_range(rnd, 0, 4) == 0 ? 0 : g_rand_int_range(rnd, 1, 30);
        VtScreen* sc = c_vt_screen_new(cols, rows, sbcap);
        VtScreen* sr = vt_screen_new(cols, rows, sbcap);
        GString* log = g_string_new(NULL);
        compare_states("new", log, sc, sr);
        gint n_feeds = g_rand_int_range(rnd, 1, 25);
        for (gint f = 0; f < n_feeds; f++) {
            GString* in = g_string_new(NULL);
            for (gint c = g_rand_int_range(rnd, 1, 30); c > 0; c--) random_chunk(in);
            /* Split at a random byte: sequences cut between feeds */
            gsize cut = g_rand_int_range(rnd, 0, in->len + 1);
            GString* a = g_string_new_len(in->str, cut);
            GString* b = g_string_new_len(in->str + cut, in->len - cut);
            feed_both(sc, sr, a, log);
            compare_states("state_mid", log, sc, sr);
            feed_both(sc, sr, b, log);
            if (g_rand_int_range(rnd, 0, 4) == 0) {
                gint nc = g_rand_int_range(rnd, -1, 45), nr = g_rand_int_range(rnd, -1, 18);
                g_string_append_printf(log, "<resize %d %d>", nc, nr);
                c_vt_screen_resize(sc, nc, nr);
                vt_screen_resize(sr, nc, nr);
            }
            compare_states("state", log, sc, sr);
            g_string_free(a, TRUE);
            g_string_free(b, TRUE);
            g_string_free(in, TRUE);
        }
        c_vt_screen_free(sc);
        vt_screen_free(sr);
        g_string_free(log, TRUE);
    }
    vt_screen_free(NULL);
    printf("%ld feeds, %ld cells, %ld comparisons, %d differences\n", feeds, cells_seen, compared, failures);
    return failures != 0;
}
