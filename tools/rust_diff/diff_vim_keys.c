/* Differential test: old C vim_keys (c_*) vs the Rust port. Each round
 * draws 500 GDK key presses (key values near the special keys, letters,
 * digits, punctuation, Unicode, random 32-bit values; random modifier
 * masks), 500 code points for vim_key_normalize(), 300 key strings in
 * Vim notation (<Esc>, <C-x>, <lt>, unknown and unterminated names, mixed
 * case, UTF-8 and lone bytes) and 300 key strings for
 * vim_keys_to_display(), and compares every result.
 * usage: run <rounds> <seed> */
#include "vim/vim_keys.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gunichar c_vim_key_from_gdk(guint keyval, GdkModifierType state);
gunichar c_vim_key_normalize(gunichar k);
void c_vim_keys_append(GString* s, gunichar k);
gchar* c_vim_keys_from_notation(const gchar* notation);
gchar* c_vim_keys_to_display(const gchar* keys);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong checks;

static void same_u(const gchar* what, guint64 ctx, guint c, guint r) {
    checks++;
    if (c != r && failures++ < 10) printf("DIFF %s ctx=%" G_GUINT64_FORMAT " C=%u Rust=%u\n", what, ctx, c, r);
}

static void same_s(const gchar* what, const gchar* in, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        gchar* e = g_strescape(in != NULL ? in : "(null)", NULL);
        gchar* ec = g_strescape(c, NULL);
        gchar* er = g_strescape(r, NULL);
        printf("DIFF %s in=\"%s\"\n  C:    \"%s\"\n  Rust: \"%s\"\n", what, e, ec, er);
        g_free(e);
        g_free(ec);
        g_free(er);
    }
    g_free(c);
    g_free(r);
}

static guint random_keyval(void) {
    static const guint SPECIAL[] = {
        GDK_KEY_Escape, GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_ISO_Enter, GDK_KEY_BackSpace, GDK_KEY_Tab,
        GDK_KEY_KP_Tab, GDK_KEY_ISO_Left_Tab, GDK_KEY_Delete, GDK_KEY_KP_Delete, GDK_KEY_Left, GDK_KEY_KP_Left,
        GDK_KEY_Right, GDK_KEY_KP_Right, GDK_KEY_Up, GDK_KEY_KP_Up, GDK_KEY_Down, GDK_KEY_KP_Down, GDK_KEY_Home,
        GDK_KEY_KP_Home, GDK_KEY_End, GDK_KEY_KP_End, GDK_KEY_Page_Up, GDK_KEY_KP_Page_Up, GDK_KEY_Page_Down,
        GDK_KEY_KP_Page_Down, GDK_KEY_Insert, GDK_KEY_KP_Insert, GDK_KEY_bracketleft, GDK_KEY_bracketright,
        GDK_KEY_backslash, GDK_KEY_asciicircum, GDK_KEY_6, GDK_KEY_underscore, GDK_KEY_minus, GDK_KEY_at,
        GDK_KEY_2, GDK_KEY_space, GDK_KEY_Shift_L, GDK_KEY_Control_L, GDK_KEY_F1, GDK_KEY_eacute, GDK_KEY_Eacute,
        GDK_KEY_KP_5, GDK_KEY_dead_acute, GDK_KEY_EuroSign, 0x1000000 + 0x263A, 0x1000000 + 0x1F600, 0,
    };
    switch (R(6)) {
        case 0: case 1: return SPECIAL[R(G_N_ELEMENTS(SPECIAL))];
        case 2: return 0x20 + R(0x5f);
        case 3: return 'A' + R(26);
        case 4: return 0xa0 + R(0x60);
        default: return R(2) ? g_rand_int(rnd) : 0xff00 + R(0x100);
    }
}

static guint random_state(void) {
    static const guint MASKS[] = {GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK, GDK_SUPER_MASK, GDK_META_MASK,
                                  GDK_LOCK_MASK, GDK_HYPER_MASK, GDK_BUTTON1_MASK};
    guint s = 0;
    for (guint i = 0; i < G_N_ELEMENTS(MASKS); i++) {
        if (R(i < 2 ? 2 : 6) == 0) s |= MASKS[i];
    }
    return s;
}

static guint random_code(void) {
    switch (R(5)) {
        case 0: return R(0x80);
        case 1: return 0xE000 + R(0x200);
        case 2: return 0xE100 + R(0x80);
        case 3: return R(0x30000);
        default: return g_rand_int(rnd);
    }
}

static const gchar* PIECES[] = {
    "<Esc>", "<esc>", "<ESC>", "<CR>", "<Enter>", "<Return>", "<BS>", "<Tab>", "<Del>", "<Left>", "<Right>",
    "<Up>", "<Down>", "<Home>", "<End>", "<PageUp>", "<PageDown>", "<Insert>", "<NL>", "<lt>", "<Space>", "<Bar>",
    "<C-r>", "<C-R>", "<c-a>", "<C-[>", "<C-m>", "<C-h>", "<C-i>", "<C-j>", "<C-@>", "<C-\\>", "<C-]>", "<C-^>",
    "<C-_>", "<C-é>", "<C-\x80>", "<C-ab>", "<C->", "<C-", "<>", "<", ">", "<foo>", "<<Esc>", "<Esc", "<C-x>>",
    "a", "b", "Z", "0", " ", "\t", "\n", "\r", "\x1b", "\x7f", "\x01", "\x1f", "é", "日本", "\xe2\x82\xac", "\xff",
    "\xc3", "\xe0\x80", "\xee\x80\x81", "\xee\x84\x92", "\xee\x87\xbf", "\xf0\x9f\x98\x80", "dd", ":wq", "<lt>Esc>",
};

static gchar* random_notation(void) {
    GString* s = g_string_new(NULL);
    gint n = R(10);
    for (gint i = 0; i < n; i++) g_string_append(s, PIECES[R(G_N_ELEMENTS(PIECES))]);
    /* Lone bytes may cut a sequence: plain text after them keeps the
     * C's g_utf8_next_char() inside the string */
    g_string_append(s, "......");
    return g_string_free(s, FALSE);
}

static gchar* random_keys(void) {
    GString* s = g_string_new(NULL);
    gint n = R(12);
    for (gint i = 0; i < n; i++) {
        if (R(4) == 0) g_string_append(s, PIECES[R(G_N_ELEMENTS(PIECES))]);
        else {
            gunichar k = random_code() % 0x110000;
            if (k == 0) k = 'x';
            g_string_append_unichar(s, k);
        }
    }
    g_string_append(s, "......");
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint rounds = argc > 1 ? atoi(argv[1]) : 10;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    for (gint round = 0; round < rounds; round++) {
        for (gint i = 0; i < 500; i++) {
            guint kv = random_keyval(), st = random_state();
            same_u("from_gdk", ((guint64)kv << 32) | st, c_vim_key_from_gdk(kv, st), vim_key_from_gdk(kv, st));
        }
        for (gint i = 0; i < 500; i++) {
            guint k = random_code();
            same_u("normalize", k, c_vim_key_normalize(k), vim_key_normalize(k));
            GString* a = g_string_new("x");
            GString* b = g_string_new("x");
            c_vim_keys_append(a, k % 0x80000000u);
            vim_keys_append(b, k % 0x80000000u);
            same_s("append", "", g_string_free(a, FALSE), g_string_free(b, FALSE));
        }
        for (gint i = 0; i < 300; i++) {
            gchar* in = random_notation();
            same_s("from_notation", in, c_vim_keys_from_notation(in), vim_keys_from_notation(in));
            gchar* keys = c_vim_keys_from_notation(in);
            same_s("display(notation)", keys, c_vim_keys_to_display(keys), vim_keys_to_display(keys));
            g_free(keys);
            g_free(in);
        }
        for (gint i = 0; i < 300; i++) {
            gchar* in = random_keys();
            same_s("to_display", in, c_vim_keys_to_display(in), vim_keys_to_display(in));
            g_free(in);
        }
        same_s("from_notation(NULL)", NULL, c_vim_keys_from_notation(NULL), vim_keys_from_notation(NULL));
        same_s("to_display(NULL)", NULL, c_vim_keys_to_display(NULL), vim_keys_to_display(NULL));
    }
    printf("%s: %d rounds, %ld checks, %d differences\n", failures ? "FAIL" : "OK", rounds, checks, failures);
    return failures ? 1 : 0;
}
