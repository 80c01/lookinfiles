/* Unit tests of editor_block_cursor (rust/lookin/src/editor/editor_block_cursor.rs)
 * and of the Rust mirror of EditorModeState (editor_modes_private.rs, every
 * field at the C offset): the block cursor tag on the character under the
 * cursor (above the other tags), the line-end box instead at a line end and
 * the end, the CSS class, a passive split view leaving the tag alone, off
 * removing the tag and hiding the box, the tag following the cursor and
 * edits (one under the cursor deleted too), raised above a later tag, the
 * box one character wide and placed for 12 frames (hidden on the next one
 * when made passive), the handlers connected once, free stopping the
 * frames and detaching the view. Needs a display: skipped without one. */
#include "editor/editor_modes_private.h"
#include "display_test.h"

#include <stddef.h>

gssize editor_mode_state_rust_offset(const gchar* field);
gsize editor_mode_state_rust_fields(void);

static void test_layout(void) {
    gsize n = 0;
#define F(f)                                                                                   \
    do {                                                                                       \
        g_assert_cmpint(editor_mode_state_rust_offset(#f), ==, (gssize)offsetof(EditorModeState, f)); \
        n++;                                                                                   \
    } while (0)
    F(tab);
    F(app);
    F(tags_initialized);
    F(np_box);
    F(np_find_bar);
    F(np_find_entry);
    F(np_replace_entry);
    F(np_replace_box);
    F(np_file_label);
    F(np_status_label);
    F(np_info_label);
    F(np_save_bar);
    F(np_save_entry);
    F(np_goto_bar);
    F(np_goto_entry);
    F(np_chord_k);
    F(np_ms);
    F(np_me);
    F(np_origin);
    F(np_setting);
    F(np_replacing);
    F(emacs_box);
    F(emacs_modeline);
    F(emacs_ml_status);
    F(emacs_ml_bufname);
    F(emacs_ml_modes);
    F(emacs_ml_pos);
    F(emacs_ml_linecol);
    F(emacs_ml_vc);
    F(emacs_minibuffer);
    F(emacs_mb_prompt);
    F(emacs_mb_entry);
    F(emacs_mb_echo);
    F(emacs_prefix);
    F(emacs_mini_mode);
    F(emacs_mark_active);
    F(emacs_mark);
    F(emacs_last_search);
    F(emacs_qr_find);
    F(emacs_qr_rep);
    F(emacs_qr_count);
    F(emacs_search_start_mark);
    F(emacs_is_steps);
    F(emacs_is_origin);
    F(emacs_is_ms);
    F(emacs_is_me);
    F(emacs_is_has);
    F(emacs_is_failing);
    F(emacs_is_wrapped);
    F(emacs_is_forward);
    F(emacs_is_setting);
    F(emacs_block_on);
    F(emacs_block_eol);
    F(emacs_block_view);
    F(emacs_block_tick);
    F(emacs_block_frames);
    F(emacs_prompt_cb);
    F(emacs_prompt_data);
    F(emacs_completions);
    F(emacs_complete_word);
    F(emacs_universal_arg);
    F(emacs_last_set_mark);
    F(emacs_recenter_step);
    F(emacs_auto_revert);
    F(org_prefix);
    F(org_revealing);
    F(vim_box);
    F(vim_statusline);
    F(vim_sl_mode);
    F(vim_sl_file);
    F(vim_sl_ruler);
    F(vim_sl_info);
    F(vim_commandline);
    F(vim_cl_prompt);
    F(vim_cl_entry);
    F(vim_cl_echo);
    F(vim_sl_showcmd);
    F(vim);
    F(vim_cl_setting);
    F(vim_cl_ctrl_r);
    F(vim_echo_sticky);
    F(vim_ctrl_w);
    F(vim_hist_prefix);
    F(vim_wild_label);
    F(vim_wild);
    F(vim_wild_orig);
    F(vim_wild_at);
    F(vim_wild_index);
    F(vim_wild_first);
    F(vim_cursor_placed);
    F(diag_shown);
#undef F
    g_assert_cmpuint(n, ==, editor_mode_state_rust_fields());
    g_assert_cmpint(editor_mode_state_rust_offset(NULL), ==, (gssize)sizeof(EditorModeState));
    g_assert_cmpint(editor_mode_state_rust_offset("nope"), ==, -1);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
} World;

static void world_init(World* w, const gchar* text) {
    memset(w, 0, sizeof *w);
    w->tab.buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->tab.buffer, text, -1);
    w->tab.mode_state = &w->st;
    w->st.tab = &w->tab;
    w->tab.mode = EDITOR_MODE_EMACS;
    w->tab.view = gtk_text_view_new_with_buffer(w->tab.buffer);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), w->tab.view);
    gtk_widget_set_size_request(scroll, 300, 200);
    w->win = display_test_window(scroll);
    spin(50);
}

static void world_clear(World* w) {
    emacs_block_cursor_free(&w->tab);
    g_signal_handlers_disconnect_matched(w->tab.buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &w->tab);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    g_object_unref(w->tab.buffer);
}

static void place(GtkTextBuffer* b, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(b, &it, offset);
    gtk_text_buffer_place_cursor(b, &it);
}

/* The offsets the block tag covers, as "s-e" (empty: none) */
static gchar* tagged(GtkTextBuffer* b) {
    GString* s = g_string_new(NULL);
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), "emacs_block_cursor");
    if (tag != NULL) {
        GtkTextIter it;
        gtk_text_buffer_get_start_iter(b, &it);
        do {
            if (gtk_text_iter_starts_tag(&it, tag)) {
                GtkTextIter e = it;
                gtk_text_iter_forward_to_tag_toggle(&e, tag);
                g_string_append_printf(s, "%d-%d", gtk_text_iter_get_offset(&it), gtk_text_iter_get_offset(&e));
            }
        } while (gtk_text_iter_forward_char(&it));
    }
    return g_string_free(s, FALSE);
}

static void check_tagged(GtkTextBuffer* b, const gchar* want) {
    gchar* got = tagged(b);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
}

static void test_block(void) {
    if (no_display()) return;
    World w;
    world_init(&w, "abc\ndef");
    GtkTextBuffer* b = w.tab.buffer;
    gtk_text_buffer_create_tag(b, "other", "weight", 700, NULL);
    place(b, 1);
    emacs_block_cursor_set(&w.tab, TRUE);
    g_assert_true(w.st.emacs_block_on);
    g_assert_true(gtk_widget_has_css_class(w.tab.view, "emacs-block-cursor"));
    g_assert_true(w.st.emacs_block_view == w.tab.view);
    check_tagged(b, "1-2");
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), "emacs_block_cursor");
    g_assert_cmpint(gtk_text_tag_get_priority(tag), ==, gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(b)) - 1);
    /* The cursor moves: the tag follows */
    place(b, 5);
    check_tagged(b, "5-6");
    /* At a line end: the box instead */
    place(b, 3);
    g_assert_cmpuint(w.st.emacs_block_tick, !=, 0); /* placed again over the next frames */
    spin(50);
    check_tagged(b, "");
    g_assert_nonnull(w.st.emacs_block_eol);
    g_assert_true(gtk_widget_get_visible(w.st.emacs_block_eol));
    g_assert_true(gtk_widget_has_css_class(w.st.emacs_block_eol, "emacs-block-cursor-eol"));
    g_assert_false(gtk_widget_get_can_target(w.st.emacs_block_eol));
    gint bw = 0, bh = 0;
    gtk_widget_get_size_request(w.st.emacs_block_eol, &bw, &bh);
    PangoLayout* m = gtk_widget_create_pango_layout(w.tab.view, "M");
    gint mw = 0, mh = 0;
    pango_layout_get_pixel_size(m, &mw, &mh);
    g_object_unref(m);
    g_assert_cmpint(bw, ==, MAX(mw, 2)); /* one character wide */
    g_assert_cmpint(bh, >=, mh);
    /* Settled after 12 frames */
    spin(600);
    g_assert_cmpuint(w.st.emacs_block_tick, ==, 0);
    g_assert_cmpint(w.st.emacs_block_frames, ==, 12);
    /* Made passive while placing: hidden on the next frame */
    place(b, 7);
    w.tab.view_passive = TRUE;
    spin(100);
    g_assert_false(gtk_widget_get_visible(w.st.emacs_block_eol));
    w.tab.view_passive = FALSE;
    /* At the end too */
    place(b, 7);
    g_assert_true(gtk_widget_get_visible(w.st.emacs_block_eol));
    /* Mid-line again: box hidden, the tag back */
    place(b, 0);
    g_assert_false(gtk_widget_get_visible(w.st.emacs_block_eol));
    check_tagged(b, "0-1");
    /* Another tag: the block tag raised above it when placed again */
    gtk_text_buffer_create_tag(b, "later", "style", PANGO_STYLE_ITALIC, NULL);
    place(b, 1);
    place(b, 0);
    g_assert_cmpint(gtk_text_tag_get_priority(tag), ==, gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(b)) - 1);
    /* The character under the cursor deleted (the cursor does not move): the
     * next one tagged */
    GtkTextIter it, e;
    gtk_text_buffer_get_iter_at_offset(b, &it, 0);
    gtk_text_buffer_get_iter_at_offset(b, &e, 1);
    gtk_text_buffer_delete(b, &it, &e);
    check_tagged(b, "0-1");
    gtk_text_buffer_get_start_iter(b, &it);
    gtk_text_buffer_insert(b, &it, "a", -1);
    place(b, 0);
    /* An edit: placed again */
    gtk_text_buffer_get_start_iter(b, &it);
    gtk_text_buffer_insert(b, &it, "zz", -1);
    check_tagged(b, "2-3");
    /* A passive view leaves the buffer's tag alone (the active view's) and hides its box */
    w.tab.view_passive = TRUE;
    place(b, 3);
    check_tagged(b, "2-3");
    g_assert_false(gtk_widget_get_visible(w.st.emacs_block_eol));
    w.tab.view_passive = FALSE;
    place(b, 4);
    check_tagged(b, "4-5");
    /* Off: no tag, no class, no box */
    emacs_block_cursor_set(&w.tab, FALSE);
    check_tagged(b, "");
    g_assert_false(gtk_widget_has_css_class(w.tab.view, "emacs-block-cursor"));
    place(b, 5);
    check_tagged(b, "");
    g_assert_false(gtk_widget_get_visible(w.st.emacs_block_eol));
    /* Set again: the buffer's handlers connected once */
    emacs_block_cursor_set(&w.tab, TRUE);
    emacs_block_cursor_set(&w.tab, TRUE);
    guint n = g_signal_handlers_block_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &w.tab);
    g_signal_handlers_unblock_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &w.tab);
    g_assert_cmpuint(n, ==, 2);
    /* Free while placing: the frames stop */
    spin(300);
    g_assert_cmpuint(w.st.emacs_block_tick, ==, 0);
    place(b, gtk_text_buffer_get_char_count(b));
    g_assert_cmpuint(w.st.emacs_block_tick, !=, 0);
    emacs_block_cursor_free(&w.tab);
    g_assert_cmpuint(w.st.emacs_block_tick, ==, 0);
    g_assert_null(w.st.emacs_block_view);
    g_assert_null(g_object_get_data(G_OBJECT(w.tab.view), "emacs-block-cursor-tab"));
    emacs_block_cursor_free(&w.tab);
    world_clear(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/editor_block_cursor/layout", test_layout);
    g_test_add_func("/editor_block_cursor/block", test_block);
    return g_test_run();
}
