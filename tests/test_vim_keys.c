/* Unit tests for src/vim/vim_keys (key codes, GDK conversion, notation) */
#include "vim/vim_keys.h"

static void test_from_gdk_special(void) {
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Escape, 0), ==, VIM_KEY_ESC);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Escape, GDK_CONTROL_MASK), ==, VIM_KEY_ESC);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Return, 0), ==, VIM_KEY_CR);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_KP_Enter, GDK_SHIFT_MASK), ==, VIM_KEY_CR);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Return, GDK_CONTROL_MASK), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_BackSpace, 0), ==, VIM_KEY_BS);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_BackSpace, GDK_SHIFT_MASK), ==, VIM_KEY_BS);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Tab, 0), ==, VIM_KEY_TAB);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Tab, GDK_SHIFT_MASK), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_ISO_Left_Tab, 0), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Delete, GDK_SHIFT_MASK), ==, VIM_KEY_DEL);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_KP_Left, 0), ==, VIM_KEY_LEFT);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Right, GDK_SHIFT_MASK), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Up, 0), ==, VIM_KEY_UP);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_KP_Down, 0), ==, VIM_KEY_DOWN);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Home, 0), ==, VIM_KEY_HOME);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_End, GDK_CONTROL_MASK), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Page_Up, 0), ==, VIM_KEY_PAGEUP);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_KP_Page_Down, 0), ==, VIM_KEY_PAGEDOWN);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Insert, 0), ==, VIM_KEY_INSERT);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_F1, 0), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Control_L, GDK_CONTROL_MASK), ==, 0);
}

static void test_from_gdk_ctrl(void) {
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_r, GDK_CONTROL_MASK), ==, VIM_KEY_CTRL('r'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_R, GDK_CONTROL_MASK), ==, VIM_KEY_CTRL('r'));
    /* Ctrl-M, Ctrl-I, Ctrl-H, Ctrl-J are the canonical keys */
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_m, GDK_CONTROL_MASK), ==, VIM_KEY_CR);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_i, GDK_CONTROL_MASK), ==, VIM_KEY_TAB);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_h, GDK_CONTROL_MASK), ==, VIM_KEY_BS);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_j, GDK_CONTROL_MASK), ==, VIM_KEY_NL);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_bracketleft, GDK_CONTROL_MASK), ==, VIM_KEY_ESC);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_bracketright, GDK_CONTROL_MASK), ==, VIM_KEY_CTRL(']'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_backslash, GDK_CONTROL_MASK), ==, VIM_KEY_CTRL('\\'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_6, GDK_CONTROL_MASK), ==, VIM_KEY_CTRL('^'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_asciicircum, GDK_CONTROL_MASK | GDK_SHIFT_MASK), ==,
                     VIM_KEY_CTRL('^'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_underscore, GDK_CONTROL_MASK | GDK_SHIFT_MASK), ==,
                     VIM_KEY_CTRL('_'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_minus, GDK_CONTROL_MASK), ==, VIM_KEY_CTRL('_'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_space, GDK_CONTROL_MASK), ==, VIM_KEY_CTRL('@'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_at, GDK_CONTROL_MASK | GDK_SHIFT_MASK), ==, VIM_KEY_CTRL('@'));
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_V, GDK_CONTROL_MASK | GDK_SHIFT_MASK), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_period, GDK_CONTROL_MASK), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_a, GDK_ALT_MASK), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_a, GDK_SUPER_MASK), ==, 0);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Escape, GDK_META_MASK), ==, 0);
}

static void test_from_gdk_text(void) {
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_a, 0), ==, 'a');
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_A, GDK_SHIFT_MASK), ==, 'A');
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_eacute, 0), ==, 0xe9);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_EuroSign, 0), ==, 0x20ac);
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_space, 0), ==, ' ');
    g_assert_cmpuint(vim_key_from_gdk(GDK_KEY_Shift_L, GDK_SHIFT_MASK), ==, 0);
}

static void test_normalize(void) {
    g_assert_cmpuint(vim_key_normalize(0x1b), ==, VIM_KEY_ESC);
    g_assert_cmpuint(vim_key_normalize('\r'), ==, VIM_KEY_CR);
    g_assert_cmpuint(vim_key_normalize(0x08), ==, VIM_KEY_BS);
    g_assert_cmpuint(vim_key_normalize(0x7f), ==, VIM_KEY_BS);
    g_assert_cmpuint(vim_key_normalize('\t'), ==, VIM_KEY_TAB);
    g_assert_cmpuint(vim_key_normalize('\n'), ==, VIM_KEY_NL);
    g_assert_cmpuint(vim_key_normalize(0x01), ==, VIM_KEY_CTRL('a'));
    g_assert_cmpuint(vim_key_normalize(0x1a), ==, VIM_KEY_CTRL('z'));
    g_assert_cmpuint(vim_key_normalize(0x00), ==, VIM_KEY_CTRL('@'));
    g_assert_cmpuint(vim_key_normalize(0x1c), ==, VIM_KEY_CTRL('\\'));
    g_assert_cmpuint(vim_key_normalize(0x1d), ==, VIM_KEY_CTRL(']'));
    g_assert_cmpuint(vim_key_normalize(0x1e), ==, VIM_KEY_CTRL('^'));
    g_assert_cmpuint(vim_key_normalize(0x1f), ==, VIM_KEY_CTRL('_'));
    g_assert_cmpuint(vim_key_normalize(VIM_KEY_CTRL('[')), ==, VIM_KEY_ESC);
    g_assert_cmpuint(vim_key_normalize(VIM_KEY_CTRL('m')), ==, VIM_KEY_CR);
    g_assert_cmpuint(vim_key_normalize(VIM_KEY_CTRL('h')), ==, VIM_KEY_BS);
    g_assert_cmpuint(vim_key_normalize(VIM_KEY_CTRL('i')), ==, VIM_KEY_TAB);
    g_assert_cmpuint(vim_key_normalize(VIM_KEY_CTRL('j')), ==, VIM_KEY_NL);
    g_assert_cmpuint(vim_key_normalize(VIM_KEY_CTRL('r')), ==, VIM_KEY_CTRL('r'));
    g_assert_cmpuint(vim_key_normalize('x'), ==, 'x');
    g_assert_cmpuint(vim_key_normalize(0xe9), ==, 0xe9);
}

static void check_notation(const gchar* notation, const gchar* shown) {
    gchar* keys = vim_keys_from_notation(notation);
    gchar* got = vim_keys_to_display(keys);
    g_assert_cmpstr(got, ==, shown);
    g_free(got);
    g_free(keys);
}

static void test_notation(void) {
    check_notation("a<Esc><C-r><lt>b<CR>", "a^[^R<b^M");
    check_notation("<esc><ENTER><Return><bs><Tab><NL>", "^[^M^M^H^I^J");
    check_notation("<Del><Left><Right><Up><Down>", "<Del><Left><Right><Up><Down>");
    check_notation("<Home><End><PageUp><PageDown><Insert>", "<Home><End><PageUp><PageDown><Insert>");
    check_notation("<Space>x<Bar>", " x|");
    check_notation("<C-[><C-m><C-h><C-i><C-j>", "^[^M^H^I^J");
    check_notation("<C-A><c-@><C-]>", "^A^@^]");
    /* Unknown, empty, unterminated and long names stay text */
    check_notation("<foo><><C-ab><Esc", "<foo><><C-ab><Esc");
    check_notation("<<Esc>>", "<^[>");
    check_notation("é<Esc>日", "é^[日");
    /* Control characters are keys */
    check_notation("\x1b\r\t\x01", "^[^M^I^A");
    gchar* empty = vim_keys_from_notation(NULL);
    g_assert_cmpstr(empty, ==, "");
    g_free(empty);
    gchar* none = vim_keys_to_display(NULL);
    g_assert_cmpstr(none, ==, "");
    g_free(none);
    GString* s = g_string_new(NULL);
    vim_keys_append(s, VIM_KEY_ESC);
    vim_keys_append(s, 'q');
    gchar* shown = vim_keys_to_display(s->str);
    g_assert_cmpstr(shown, ==, "^[q");
    g_free(shown);
    g_string_free(s, TRUE);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/vim_keys/from_gdk_special", test_from_gdk_special);
    g_test_add_func("/vim_keys/from_gdk_ctrl", test_from_gdk_ctrl);
    g_test_add_func("/vim_keys/from_gdk_text", test_from_gdk_text);
    g_test_add_func("/vim_keys/normalize", test_normalize);
    g_test_add_func("/vim_keys/notation", test_notation);
    return g_test_run();
}
