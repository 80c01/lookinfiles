/* Differential test of html_tags (tools/rust_difftest.sh
 * src/markup/html_tags.c), on the frame of gtk_side.h.
 *
 * Each round: a text buffer, some of the tags made beforehand with other
 * properties (ensure keeps them), the fonts and palette set to random
 * values or not; ensure_html_tags() called once or twice, then the palette
 * and fonts changed and the role tags refreshed (text_tags_refresh_all()).
 * Compared after each call: every tag of the table with every property it
 * sets (text_dump.h); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "markup/html_tags.h"
#include "theme/fonts.h"
#include "theme/palette.h"
#include "theme/text_tags.h"
#include "gtk_side.h"
#include "text_dump.h"

void c_ensure_html_tags(GtkTextBuffer* buffer);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const NAMES[] = {"html_h1", "html_code", "html_li_ul_d3", "html_li_p_ol_d7", "html_table",
                                     "html_sup", "html_strike", "html_li_task_d0", "other"};
static const gchar* const COLORS[] = {"#102030", "#ff8800", "#abcdef", "#000000", "#ffffff"};
static const gchar* const FAMILIES[] = {"Monospace", "DejaVu Sans", "Serif", "Noto Sans Mono"};

static void randomize_theme(void) {
    if (gtk_side_pick(2) == 0) {
        palette_reset();
        fonts_reset();
        return;
    }
    for (gint i = 0; i < 6; i++) palette_set(gtk_side_pick(PAL_COUNT), GTK_SIDE_SOME(COLORS));
    fonts_set(FONT_CODE, GTK_SIDE_SOME(FAMILIES), 10 + gtk_side_pick(8));
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        randomize_theme();
        GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
        gint pre = gtk_side_pick(4);
        for (gint i = 0; i < pre; i++) {
            const gchar* n = GTK_SIDE_SOME(NAMES);
            if (gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), n) == NULL)
                gtk_text_buffer_create_tag(buf, n, "weight", 300 + i, "left-margin", 3, NULL);
        }
        GString* s = g_string_new(NULL);
        gint calls = 1 + gtk_side_pick(2);
        for (gint k = 0; k < calls; k++) {
            CALL(ensure_html_tags)(buf);
            g_string_append_printf(s, "call %d\n", k);
            text_dump_tags(s, buf);
        }
        randomize_theme();
        text_tags_refresh_all();
        g_string_append(s, "refreshed\n");
        text_dump_tags(s, buf);
        gchar* label = g_strdup_printf("round %u", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_free(s, TRUE);
        g_object_unref(buf);
    }
    palette_reset();
    fonts_reset();
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "html_tags", run);
}
