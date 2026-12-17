/* Unit tests of term_widget (rust/lookin/src/terminal/term_widget.rs), the
 * built-in terminal of builds without VTE (make BUILTIN_TERM=yes; skipped
 * in the others): a program run on its pty (what it prints drawn, its
 * title, its exit status), a second spawn refused, a missing program shown,
 * keys turned into xterm sequences (arrows with modifiers, application
 * cursor, F keys, Ctrl+letters, Alt+letter, BackSpace, Shift+Tab), the
 * paste (line breaks, control characters dropped, bracketed), a word
 * selected by a double click and copied, the wheel and Shift+PgUp on the
 * scrollback, colours and font, the measures. Needs a display. */
#include "display_test.h"
#include <glib/gstdio.h>
#include <string.h>

#ifdef HAVE_BUILTIN_TERM
#include "terminal/term_widget.h"

static GtkWidget* win;
static GtkWidget* term;
static gchar* dir;
static gchar* in_log;
static gint exit_status;
static gint titles;
static GError* spawn_error;
static gboolean spawned;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Until cond(), at most 10 s */
static gboolean wait_for(gboolean (*cond)(void)) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!cond() && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    return cond();
}

static void on_exited(VteTerminal* t, gint status, gpointer data) {
    (void)t;
    (void)data;
    exit_status = status;
}

static void on_title(VteTerminal* t, const char* name, gpointer data) {
    (void)t;
    (void)data;
    g_assert_cmpstr(name, ==, VTE_TERMPROP_XTERM_TITLE);
    titles++;
}

static void on_spawned(VteTerminal* t, GPid pid, GError* error, gpointer data) {
    g_assert_true(GTK_WIDGET(t) == term);
    g_assert_true(data == &spawned);
    g_assert_true(error != NULL || pid != 0);
    g_clear_error(&spawn_error);
    spawn_error = error != NULL ? g_error_copy(error) : NULL;
    spawned = TRUE;
}

static void setup(void) {
    dir = g_dir_make_tmp("test-term-widget-XXXXXX", NULL);
    in_log = g_build_filename(dir, "in.log", NULL);
    g_setenv("IN_LOG", in_log, TRUE);
    gchar* prog = g_build_filename(dir, "prog", NULL);
    /* Prints a title and a word, logs what it reads in hex, exits 3 on Ctrl+D */
    g_assert_true(g_file_set_contents(prog,
                                      "#!/bin/sh\n"
                                      "stty raw -echo 2>/dev/null\n"
                                      "printf '\\033]0;the title\\007hello-world 42'\n"
                                      "while :; do\n"
                                      "  b=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n')\n"
                                      "  [ -z \"$b\" ] && exit 0\n"
                                      "  printf '%s ' \"$b\" >> \"$IN_LOG\"\n"
                                      "  [ \"$b\" = 04 ] && exit 3\n"
                                      "done\n",
                                      -1, NULL));
    g_chmod(prog, 0755);
    g_free(prog);
    term = vte_terminal_new();
    g_signal_connect(term, "child-exited", G_CALLBACK(on_exited), NULL);
    g_signal_connect(term, "termprop-changed::" VTE_TERMPROP_XTERM_TITLE, G_CALLBACK(on_title), NULL);
    exit_status = -100;
    titles = 0;
    spawned = FALSE;
    win = display_test_window(term);
    gtk_window_set_default_size(GTK_WINDOW(win), 500, 300);
    spin(100);
}

static void teardown(void) {
    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
    g_clear_error(&spawn_error);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(dir);
    g_free(in_log);
}

static gboolean has_title(void) {
    return vte_terminal_get_termprop_string_by_id(VTE_TERMINAL(term), VTE_PROPERTY_ID_XTERM_TITLE, NULL) != NULL;
}

static gboolean has_exited(void) {
    return exit_status != -100;
}

static gchar* want_in;

static gboolean read_wanted(void) {
    gchar* text = NULL;
    g_file_get_contents(in_log, &text, NULL, NULL);
    gboolean yes = g_strcmp0(text, want_in) == 0;
    g_free(text);
    return yes;
}

/* What the program read since the last check, as hex bytes */
static void check_read(const gchar* want) {
    g_free(want_in);
    want_in = g_strdup(want);
    gboolean ok = wait_for(read_wanted);
    if (!ok) {
        gchar* text = NULL;
        g_file_get_contents(in_log, &text, NULL, NULL);
        g_assert_cmpstr(text, ==, want);
        g_free(text);
    }
    g_unlink(in_log);
}

static void run_prog(void) {
    gchar* prog = g_build_filename(dir, "prog", NULL);
    gchar* argv[] = {prog, NULL};
    vte_terminal_spawn_async(VTE_TERMINAL(term), VTE_PTY_DEFAULT, dir, argv, NULL, 0, NULL, NULL, NULL, -1, NULL,
                             on_spawned, &spawned);
    g_free(prog);
    g_assert_true(spawned);
    g_assert_null(spawn_error);
}

static void press(guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(term);
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) {
            gboolean handled = FALSE;
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
}

static GObject* gesture(GType type, guint button) {
    GListModel* ctrls = gtk_widget_observe_controllers(term);
    GObject* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) && (button == 0 || gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button))
            found = c;
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return found;
}

static void test_program(void) {
    if (no_display()) return;
    setup();
    run_prog();
    g_assert_true(wait_for(has_title));
    g_assert_cmpint(titles, ==, 1);
    gsize size = 0;
    g_assert_cmpstr(vte_terminal_get_termprop_string_by_id(VTE_TERMINAL(term), VTE_PROPERTY_ID_XTERM_TITLE, &size), ==,
                    "the title");
    g_assert_cmpuint(size, ==, 9);
    g_assert_null(vte_terminal_get_termprop_string_by_id(VTE_TERMINAL(term), 0, &size));
    g_assert_cmpuint(size, ==, 0);
    /* A second program refused while one runs */
    gchar* argv[] = {"true", NULL};
    vte_terminal_spawn_async(VTE_TERMINAL(term), VTE_PTY_DEFAULT, NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL,
                             NULL, -1, NULL, on_spawned, &spawned);
    g_assert_nonnull(spawn_error);
    g_assert_true(g_error_matches(spawn_error, G_IO_ERROR, G_IO_ERROR_BUSY));
    /* Text typed reaches it; Ctrl+D: it exits 3 */
    vte_terminal_feed_child(VTE_TERMINAL(term), "ab", -1);
    vte_terminal_feed_child(VTE_TERMINAL(term), "xyz", 1);
    vte_terminal_feed_child(VTE_TERMINAL(term), NULL, -1);
    check_read("61 62 78 ");
    vte_terminal_feed_child(VTE_TERMINAL(term), "\004", 1);
    g_assert_true(wait_for(has_exited));
    g_assert_true(WIFEXITED(exit_status));
    g_assert_cmpint(WEXITSTATUS(exit_status), ==, 3);
    /* Nothing goes to a program gone */
    vte_terminal_feed_child(VTE_TERMINAL(term), "q", -1);
    teardown();

    /* A missing program: the error shown, no pid */
    setup();
    gchar* missing[] = {"no-such-program-here", NULL};
    vte_terminal_spawn_async(VTE_TERMINAL(term), VTE_PTY_DEFAULT, NULL, missing, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL,
                             NULL, -1, NULL, on_spawned, &spawned);
    g_assert_nonnull(spawn_error);
    teardown();
}

static void test_keys(void) {
    if (no_display()) return;
    setup();
    run_prog();
    g_assert_true(wait_for(has_title));
    press(GDK_KEY_Up, 0);
    check_read("1b 5b 41 ");
    press(GDK_KEY_Left, GDK_CONTROL_MASK | GDK_SHIFT_MASK);
    check_read("1b 5b 31 3b 36 44 ");
    press(GDK_KEY_F1, 0);
    check_read("1b 4f 50 ");
    press(GDK_KEY_F5, GDK_ALT_MASK);
    check_read("1b 5b 31 35 3b 33 7e ");
    press(GDK_KEY_Delete, 0);
    check_read("1b 5b 33 7e ");
    press(GDK_KEY_c, GDK_CONTROL_MASK);
    check_read("03 ");
    press(GDK_KEY_bracketleft, GDK_CONTROL_MASK);
    check_read("1b ");
    press(GDK_KEY_x, GDK_ALT_MASK);
    check_read("1b 78 ");
    press(GDK_KEY_BackSpace, 0);
    check_read("7f ");
    press(GDK_KEY_BackSpace, GDK_CONTROL_MASK);
    check_read("08 ");
    press(GDK_KEY_Tab, GDK_SHIFT_MASK);
    check_read("1b 5b 5a ");
    press(GDK_KEY_Return, GDK_ALT_MASK);
    check_read("1b 0d ");
    press(GDK_KEY_F3, 0);
    check_read("1b 4f 52 ");
    press(GDK_KEY_F11, 0);
    check_read("1b 5b 32 33 7e ");
    press(GDK_KEY_2, GDK_CONTROL_MASK);
    check_read("00 ");
    press(GDK_KEY_8, GDK_CONTROL_MASK);
    check_read("7f ");
    press(GDK_KEY_slash, GDK_CONTROL_MASK);
    check_read("1f ");
    /* Application cursor mode (set by the program; fed here) */
    vte_terminal_feed(VTE_TERMINAL(term), "\033[?1h", -1);
    press(GDK_KEY_Down, 0);
    check_read("1b 4f 42 ");
    /* Paste: line breaks as Enter, control characters dropped; bracketed */
    gdk_clipboard_set_text(gtk_widget_get_clipboard(term), "a\r\nb\nc\x01\td");
    vte_terminal_paste_clipboard(VTE_TERMINAL(term));
    check_read("61 0d 62 0d 63 09 64 ");
    vte_terminal_feed(VTE_TERMINAL(term), "\033[?2004h", -1);
    gdk_clipboard_set_text(gtk_widget_get_clipboard(term), "p");
    vte_terminal_paste_clipboard(VTE_TERMINAL(term));
    check_read("1b 5b 32 30 30 7e 70 1b 5b 32 30 31 7e ");
    /* Focus events reported once asked */
    vte_terminal_feed(VTE_TERMINAL(term), "\033[?1004h", -1);
    GtkWidget* other = gtk_button_new();
    gtk_widget_grab_focus(term);
    spin(30);
    g_unlink(in_log);
    g_object_ref_sink(other);
    gtk_window_set_focus(GTK_WINDOW(win), NULL);
    check_read("1b 5b 4f ");
    gtk_widget_grab_focus(term);
    check_read("1b 5b 49 ");
    g_object_unref(other);
    teardown();
}

static void test_selection_scroll(void) {
    if (no_display()) return;
    setup();
    PangoFontDescription* font = pango_font_description_from_string("Monospace 10");
    vte_terminal_set_font(VTE_TERMINAL(term), font);
    pango_font_description_free(font);
    gint min = 0, nat = 0;
    gtk_widget_measure(term, GTK_ORIENTATION_VERTICAL, -1, &min, &nat, NULL, NULL);
    g_assert_cmpint(min, >, 0);
    g_assert_cmpint(nat, ==, min * 24);
    gint cell_h = min;
    gtk_widget_measure(term, GTK_ORIENTATION_HORIZONTAL, -1, &min, &nat, NULL, NULL);
    g_assert_cmpint(nat, >, min * 30);
    double cell_w = nat / 80.0;
    run_prog();
    g_assert_true(wait_for(has_title));
    spin(50);
    /* A double click on the word: selected (word characters: - too) and copied */
    GObject* click = gesture(GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_PRIMARY);
    g_signal_emit_by_name(click, "pressed", 2, cell_w * 3.5, cell_h / 2.0);
    vte_terminal_copy_clipboard_format(VTE_TERMINAL(term), VTE_FORMAT_TEXT);
    gchar* copied = NULL;
    GdkClipboard* cb = gtk_widget_get_clipboard(term);
    GdkContentProvider* content = gdk_clipboard_get_content(cb);
    g_assert_nonnull(content);
    GValue value = G_VALUE_INIT;
    g_value_init(&value, G_TYPE_STRING);
    g_assert_true(gdk_content_provider_get_value(content, &value, NULL));
    copied = g_value_dup_string(&value);
    g_value_unset(&value);
    g_assert_cmpstr(copied, ==, "hello-world");
    g_free(copied);
    /* A single click drops it: nothing more copied */
    g_signal_emit_by_name(click, "pressed", 1, 1.0, 1.0);
    gdk_clipboard_set_text(cb, "kept");
    vte_terminal_copy_clipboard_format(VTE_TERMINAL(term), VTE_FORMAT_TEXT);
    content = gdk_clipboard_get_content(cb);
    g_value_init(&value, G_TYPE_STRING);
    g_assert_true(gdk_content_provider_get_value(content, &value, NULL));
    g_assert_cmpstr(g_value_get_string(&value), ==, "kept");
    g_value_unset(&value);
    /* Lines into the scrollback; the wheel scrolls back, typing comes back
     * down; on the alternate screen the wheel sends arrows */
    for (gint i = 0; i < 60; i++) vte_terminal_feed(VTE_TERMINAL(term), "line\r\n", -1);
    GObject* wheel = gesture(GTK_TYPE_EVENT_CONTROLLER_SCROLL, 0);
    gboolean handled = FALSE;
    g_signal_emit_by_name(wheel, "scroll", 0.0, -1.0, &handled);
    g_assert_true(handled);
    vte_terminal_feed(VTE_TERMINAL(term), "\033[?1049h", -1);
    g_unlink(in_log);
    g_signal_emit_by_name(wheel, "scroll", 0.0, 1.0, &handled);
    check_read("1b 5b 42 1b 5b 42 1b 5b 42 ");
    /* Half notches: 1.5 lines each, the half kept for the next one */
    g_signal_emit_by_name(wheel, "scroll", 0.0, 0.5, &handled);
    g_signal_emit_by_name(wheel, "scroll", 0.0, 0.5, &handled);
    check_read("1b 5b 42 1b 5b 42 1b 5b 42 ");
    /* Colours: drawn without error */
    GdkRGBA fg = {1, 1, 0, 1}, bg = {0, 0, 0.3f, 1};
    vte_terminal_set_colors(VTE_TERMINAL(term), &fg, &bg, NULL, 0);
    vte_terminal_set_color_cursor(VTE_TERMINAL(term), &fg);
    vte_terminal_set_color_highlight(VTE_TERMINAL(term), NULL);
    vte_terminal_feed(VTE_TERMINAL(term), "\033[1;3;4;9;38;5;200;48;2;1;2;3mstyled \xe4\xb8\xad\033[0m", -1);
    spin(50);
    teardown();
}

/* What the terminal draws once the screen is cleared and text fed: the
 * checksum of its pixels (caller frees) */
static gchar* drawn(const gchar* text, gssize len) {
    vte_terminal_feed(VTE_TERMINAL(term), "\033[0m\033[2J\033[H", -1);
    vte_terminal_feed(VTE_TERMINAL(term), text, len);
    cairo_surface_t* s = display_test_render(term);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(s),
                                             (gsize)cairo_image_surface_get_stride(s) * cairo_image_surface_get_height(s));
    cairo_surface_destroy(s);
    return sum;
}

static void assert_drawn(const gchar* a, const gchar* b, gboolean same) {
    gchar* da = drawn(a, -1);
    gchar* db = drawn(b, -1);
    if (same) {
        g_assert_cmpstr(da, ==, db);
    } else {
        g_assert_cmpstr(da, !=, db);
    }
    g_free(da);
    g_free(db);
}

/* The copied text (the clipboard, or the primary selection) */
static gchar* clipboard_text(GdkClipboard* cb) {
    GdkContentProvider* content = gdk_clipboard_get_content(cb);
    if (content == NULL) return NULL;
    GValue value = G_VALUE_INIT;
    g_value_init(&value, G_TYPE_STRING);
    gchar* text = gdk_content_provider_get_value(content, &value, NULL) ? g_value_dup_string(&value) : NULL;
    g_value_unset(&value);
    return text;
}

static gchar* copied_now(void) {
    GdkClipboard* cb = gtk_widget_get_clipboard(term);
    gdk_clipboard_set_text(cb, "kept");
    vte_terminal_copy_clipboard_format(VTE_TERMINAL(term), VTE_FORMAT_TEXT);
    return clipboard_text(cb);
}

static void drag(GObject* g, double x0, double y0, double dx, double dy) {
    g_signal_emit_by_name(g, "drag-begin", x0, y0);
    g_signal_emit_by_name(g, "drag-update", dx, dy);
    g_signal_emit_by_name(g, "drag-end", dx, dy);
}

/* Pixels close to red in a rectangle of what the terminal draws */
static gint red_pixels(gint x0, gint y0, gint x1, gint y1) {
    cairo_surface_t* s = display_test_render(term);
    gint n = 0, stride = cairo_image_surface_get_stride(s);
    const guchar* data = cairo_image_surface_get_data(s);
    for (gint y = y0; y < y1 && y < cairo_image_surface_get_height(s); y++) {
        for (gint x = x0; x < x1 && x < cairo_image_surface_get_width(s); x++) {
            guint32 px = ((const guint32*)(data + y * stride))[x];
            n += ((px >> 16) & 0xff) > 200 && ((px >> 8) & 0xff) < 60 && (px & 0xff) < 60;
        }
    }
    cairo_surface_destroy(s);
    return n;
}

static gchar* render_sum(void) {
    cairo_surface_t* s = display_test_render(term);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(s),
                                             (gsize)cairo_image_surface_get_stride(s) * cairo_image_surface_get_height(s));
    cairo_surface_destroy(s);
    return sum;
}

static gchar* word_at(double x, double y) {
    GObject* click = gesture(GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_PRIMARY);
    g_signal_emit_by_name(click, "pressed", 2, x, y);
    return copied_now();
}

static void test_drawing(void) {
    if (no_display()) return;
    setup();
    PangoFontDescription* font = pango_font_description_from_string("Monospace 12");
    vte_terminal_set_font(VTE_TERMINAL(term), font);
    pango_font_description_free(font);
    /* The attributes: each drawn; hidden text as spaces; an underlined space */
    assert_drawn("\033[1mX", "X", FALSE);
    assert_drawn("\033[2mX", "X", FALSE);
    assert_drawn("\033[7mX", "X", FALSE);
    assert_drawn("\033[9mX", "X", FALSE);
    assert_drawn("\033[8mX", " ", TRUE);
    assert_drawn("\033[4m ", " ", FALSE);
    /* A colour change splits the runs of text and of background */
    assert_drawn("\033[31mX\033[32mY", "\033[31mXY", FALSE);
    assert_drawn("\033[41m \033[42m ", "\033[41m  ", FALSE);
    /* The default palette's bright black: 0.5 grey */
    assert_drawn("\033[90mX", "\033[38;2;128;128;128mX", TRUE);
    /* A palette of 16 set: the bright colours from it */
    GdkRGBA palette[16];
    for (gint i = 0; i < 16; i++) palette[i] = (GdkRGBA){(i % 8) / 8.0f, 0.5f, 1.0f - (i % 8) / 8.0f, 1};
    vte_terminal_set_colors(VTE_TERMINAL(term), NULL, NULL, palette, 16);
    assert_drawn("\033[91mX", "\033[31mX", TRUE);
    assert_drawn("\033[91mX", "\033[32mX", FALSE);
    /* A length given: only that much fed */
    gchar* a = drawn("XY", 1);
    gchar* b = drawn("X", -1);
    g_assert_cmpstr(a, ==, b);
    g_free(a);
    g_free(b);

    /* Selections: a word with wide characters, a drag backwards on a row,
     * the drag of a double click not moving, the primary selection */
    gint cell_h = 0, nat = 0;
    gtk_widget_measure(term, GTK_ORIENTATION_VERTICAL, -1, &cell_h, &nat, NULL, NULL);
    gint min_w = 0;
    gtk_widget_measure(term, GTK_ORIENTATION_HORIZONTAL, -1, &min_w, &nat, NULL, NULL);
    double cell_w = nat / 80.0;
    g_free(drawn("a\xe4\xb8\xad" "b c abcdefghij", -1));
    GObject* click = gesture(GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_PRIMARY);
    g_signal_emit_by_name(click, "pressed", 2, cell_w * 0.5, cell_h / 2.0);
    gchar* text = copied_now();
    g_assert_cmpstr(text, ==, "a\xe4\xb8\xad" "b");
    g_free(text);
    text = clipboard_text(gtk_widget_get_primary_clipboard(term));
    g_assert_cmpstr(text, ==, "a\xe4\xb8\xad" "b");
    g_free(text);
    GObject* drag_g = gesture(GTK_TYPE_GESTURE_DRAG, 0);
    g_assert_nonnull(drag_g);
    double y = cell_h / 2.0;
    drag(drag_g, cell_w * 9.5, y, cell_w * 4, 0);
    gchar* forward = copied_now();
    drag(drag_g, cell_w * 13.5, y, -cell_w * 4, 0);
    gchar* backward = copied_now();
    g_assert_cmpstr(forward, !=, "kept");
    g_assert_cmpstr(forward, ==, backward);
    g_free(forward);
    g_free(backward);
    /* The drag of a double click, not moving: its word kept */
    g_signal_emit_by_name(click, "pressed", 2, cell_w * 0.5, y);
    drag(drag_g, cell_w * 0.5, y, 0, 0);
    text = copied_now();
    g_assert_cmpstr(text, ==, "a\xe4\xb8\xad" "b");
    g_free(text);

    /* The scrollback: the wheel goes back */
    GString* lines = g_string_new(NULL);
    for (gint i = 0; i < 80; i++) g_string_append_printf(lines, "line %d\r\n", i);
    gchar* bottom = drawn(lines->str, -1);
    g_string_free(lines, TRUE);
    GObject* wheel = gesture(GTK_TYPE_EVENT_CONTROLLER_SCROLL, 0);
    gboolean handled = FALSE;
    g_signal_emit_by_name(wheel, "scroll", 0.0, -1.0, &handled);
    cairo_surface_t* s = display_test_render(term);
    gchar* back = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(s),
                                              (gsize)cairo_image_surface_get_stride(s) * cairo_image_surface_get_height(s));
    cairo_surface_destroy(s);
    g_assert_cmpstr(back, !=, bottom);
    g_free(bottom);
    g_free(back);
    /* Shift+PgUp: a page back (the rows but one): the top row then line
     * 82 - 2 * rows of the 81 */
    gint rows = gtk_widget_get_height(term) / cell_h;
    g_assert_cmpint(rows, >, 2);
    g_assert_cmpint(rows, <, 41);
    lines = g_string_new(NULL);
    for (gint i = 0; i < 80; i++) g_string_append_printf(lines, "line %d\r\n", i);
    press(GDK_KEY_Page_Down, GDK_SHIFT_MASK); /* back at the bottom */
    g_free(drawn(lines->str, -1));
    g_string_free(lines, TRUE);
    press(GDK_KEY_Page_Up, GDK_SHIFT_MASK);
    text = word_at(cell_w * 5.5, cell_h / 2.0);
    gchar* want = g_strdup_printf("%d", 82 - 2 * rows);
    g_assert_cmpstr(text, ==, want);
    g_free(want);
    g_free(text);
    /* A selection of blanks copies nothing */
    press(GDK_KEY_Page_Down, GDK_SHIFT_MASK);
    g_free(drawn("", -1));
    drag(drag_g, cell_w * 40.5, cell_h * 2.5, cell_w * 10, 0);
    text = copied_now();
    g_assert_cmpstr(text, ==, "kept");
    g_free(text);
    /* The cursor on a wide character: as wide */
    GdkRGBA red = {1, 0, 0, 1};
    vte_terminal_set_color_cursor(VTE_TERMINAL(term), &red);
    gtk_widget_grab_focus(term);
    g_free(drawn("\xe4\xb8\xad\033[2D", -1));
    g_assert_cmpint(red_pixels((gint)(cell_w * 1.2), 0, (gint)(cell_w * 1.8), cell_h), >, 0);
    g_free(drawn("ab\033[2D", -1));
    g_assert_cmpint(red_pixels((gint)(cell_w * 1.2), 0, (gint)(cell_w * 1.8), cell_h), ==, 0);
    teardown();

    /* A view scrolled back stays on its lines as the program prints */
    setup();
    gchar* late[] = {"/bin/sh", "-c", "sleep 1.5; printf 'late\\n'; sleep 30", NULL};
    vte_terminal_spawn_async(VTE_TERMINAL(term), VTE_PTY_DEFAULT, dir, late, NULL, 0, NULL, NULL, NULL, -1, NULL,
                             on_spawned, &spawned);
    g_assert_null(spawn_error);
    lines = g_string_new(NULL);
    for (gint i = 0; i < 80; i++) g_string_append_printf(lines, "line %d\r\n", i);
    vte_terminal_feed(VTE_TERMINAL(term), lines->str, -1);
    g_string_free(lines, TRUE);
    wheel = gesture(GTK_TYPE_EVENT_CONTROLLER_SCROLL, 0);
    g_signal_emit_by_name(wheel, "scroll", 0.0, -2.0, &handled);
    back = render_sum();
    spin(2500);
    gchar* kept = render_sum();
    g_assert_cmpstr(kept, ==, back);
    g_free(kept);
    g_free(back);
    teardown();

    /* A program by name without G_SPAWN_SEARCH_PATH: not looked up in PATH
     * (its exec fails: 127) */
    setup();
    gchar* by_name[] = {"true", NULL};
    vte_terminal_spawn_async(VTE_TERMINAL(term), VTE_PTY_DEFAULT, dir, by_name, NULL, 0, NULL, NULL, NULL, -1, NULL,
                             on_spawned, &spawned);
    g_assert_null(spawn_error);
    g_assert_true(wait_for(has_exited));
    g_assert_true(WIFEXITED(exit_status));
    g_assert_cmpint(WEXITSTATUS(exit_status), ==, 127);
    teardown();

    /* A missing program's error drawn */
    setup();
    gchar* blank = drawn("", -1);
    gchar* missing[] = {"no-such-program-here", NULL};
    vte_terminal_spawn_async(VTE_TERMINAL(term), VTE_PTY_DEFAULT, NULL, missing, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL,
                             NULL, -1, NULL, on_spawned, &spawned);
    g_assert_nonnull(spawn_error);
    s = display_test_render(term);
    gchar* err = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(s),
                                             (gsize)cairo_image_surface_get_stride(s) * cairo_image_surface_get_height(s));
    cairo_surface_destroy(s);
    g_assert_cmpstr(err, !=, blank);
    g_free(err);
    g_free(blank);
    teardown();
}

#endif

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
#ifdef HAVE_BUILTIN_TERM
    g_test_add_func("/term_widget/program", test_program);
    g_test_add_func("/term_widget/keys", test_keys);
    g_test_add_func("/term_widget/selection_scroll", test_selection_scroll);
    g_test_add_func("/term_widget/drawing", test_drawing);
#endif
    return g_test_run();
}
