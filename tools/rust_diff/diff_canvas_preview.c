/* Differential test of canvas_preview (tools/rust_difftest.sh
 * src/canvas/canvas_preview.c), on the frame of gtk_side.h and
 * canvas_page_side.h (its notes).
 *
 * Each round: a window with a preview stack (another page in it now and
 * then), notes of random blocks (text, pictures, tables, shapes, lines,
 * some bound), an empty note, a broken page.xml, a missing folder. Random
 * steps: canvas_preview_show() of one of them (NULL app, app without a
 * stack, NULL folder too), the stack's other page shown, the preview
 * zoomed with Ctrl+wheel. Compared after each step: the result, the stack's
 * pages (names, visible one), the preview page's widget tree (read-only
 * texts, targets, focus, sizes, the blocks), what it draws, every message
 * logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_preview.h"
#include "canvas_page_side.h"

gboolean c_canvas_preview_show(AppData* app, const gchar* dir);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* Some lines of the note at dir bound to other blocks (their points left
 * where they are: the preview moves them to the blocks) */
static void bind_some(const gchar* dir) {
    CanvasDoc* doc = canvas_doc_load(dir, NULL);
    if (doc == NULL) return;
    guint n = doc->blocks->len;
    for (guint i = 0; i < n; i++) {
        CanvasBlock* b = g_ptr_array_index(doc->blocks, i);
        if (b->points == NULL || b->points->len < 2 || gtk_side_pick(2) == 0) continue;
        CanvasBlock* to = g_ptr_array_index(doc->blocks, gtk_side_pick((gint)n));
        if (to != b && to->points == NULL) b->start_id = to->id;
        to = g_ptr_array_index(doc->blocks, gtk_side_pick((gint)n));
        if (to != b && to->points == NULL) b->end_id = to->id;
    }
    canvas_doc_save(doc, dir, NULL);
    canvas_doc_free(doc);
}

/* The surface under w: whether it takes the focus or the pointer */
static void surface_flags(GtkWidget* w, GString* s) {
    if (gtk_widget_has_css_class(w, "canvas-surface")) {
        g_string_append_printf(s, "surface can_focus %d can_target %d\n", gtk_widget_get_can_focus(w),
                               gtk_widget_get_can_target(w));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        surface_flags(c, s);
    }
}

static void stack_state(GtkWidget* stack, GString* s) {
    GtkWidget* vis = gtk_stack_get_visible_child(GTK_STACK(stack));
    g_string_append(s, "stack");
    for (GtkWidget* c = gtk_widget_get_first_child(stack); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        const gchar* name = gtk_stack_page_get_name(gtk_stack_get_page(GTK_STACK(stack), c));
        g_string_append_printf(s, " [%s%s %s]", name != NULL ? name : "-", c == vis ? " shown" : "",
                               G_OBJECT_TYPE_NAME(c));
    }
    g_string_append_c(s, '\n');
    GtkWidget* page = gtk_stack_get_child_by_name(GTK_STACK(stack), "canvas");
    if (page != NULL) {
        gchar* tree = widget_dump(page);
        g_string_append(s, tree);
        g_free(tree);
        surface_flags(page, s);
        if (page == vis) {
            gchar* pix = widget_dump_render(page);
            if (pix != NULL) g_string_append_printf(s, "drawn %s\n", pix);
            g_free(pix);
        }
    }
}

static void run(guint rounds) {
    GString* s = g_string_new(NULL);
    /* No scroll bar fading in or out while drawn */
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        gchar* base = g_strdup_printf("%s/preview-%d-%u", gtk_side_dir, gtk_side_me, round);
        gchar* notes[6];
        for (gint i = 0; i < 3; i++) {
            notes[i] = g_strdup_printf("%s/note%d", base, i);
            page_side_note(notes[i], 1 + gtk_side_pick(8));
            bind_some(notes[i]);
        }
        notes[3] = g_strdup_printf("%s/empty", base);
        page_side_note(notes[3], 0);
        notes[4] = g_strdup_printf("%s/broken", base);
        g_mkdir_with_parents(notes[4], 0755);
        gchar* xml = g_build_filename(notes[4], "page.xml", NULL);
        g_file_set_contents(xml, "<canvas><text x=", -1, NULL);
        g_free(xml);
        notes[5] = g_strdup_printf("%s/missing", base);
        AppData* app = g_new0(AppData, 1);
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 640, 480);
        GtkWidget* stack = gtk_stack_new();
        if (gtk_side_pick(2) == 0) gtk_stack_add_named(GTK_STACK(stack), gtk_label_new("other"), "other");
        gtk_window_set_child(GTK_WINDOW(win), stack);
        app->preview_stack = stack;
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 80);
        gint steps = 3 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            gint k = gtk_side_pick(10);
            if (k <= 6) {
                gint n = gtk_side_pick(7);
                gint odd = gtk_side_pick(14);
                const gchar* dir = n == 6 ? NULL : notes[n];
                if (odd == 1) app->preview_stack = NULL;
                gboolean r = CALL(canvas_preview_show)(odd == 0 ? NULL : app, dir);
                app->preview_stack = stack;
                g_string_append_printf(s, "show %d odd %d -> %d\n", n, odd, r);
            } else if (k == 7) {
                GtkWidget* other = gtk_stack_get_child_by_name(GTK_STACK(stack), "other");
                if (other != NULL) gtk_stack_set_visible_child(GTK_STACK(stack), other);
                g_string_append(s, "other shown\n");
            } else if (k == 8) {
                GtkWidget* page = gtk_stack_get_child_by_name(GTK_STACK(stack), "canvas");
                if (page != NULL) gtk_stack_set_visible_child(GTK_STACK(stack), page);
                g_string_append(s, "canvas shown\n");
            } else {
                /* Ctrl+wheel over the preview */
                const gchar* args[] = {"mousemove", "--window", "%w", "200", "200", NULL};
                gtk_side_xdotool(win, args);
                const gchar* down[] = {"keydown", "ctrl", NULL};
                gtk_side_xdotool(win, down);
                const gchar* wheel[] = {"click", gtk_side_pick(2) ? "4" : "5", NULL};
                gtk_side_xdotool(win, wheel);
                const gchar* up[] = {"keyup", "ctrl", NULL};
                gtk_side_xdotool(win, up);
                g_string_append(s, "ctrl wheel\n");
            }
            gtk_side_wait(win, 80);
            stack_state(stack, s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            page_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
        g_free(app);
        for (gint i = 0; i < 6; i++) g_free(notes[i]);
        gtk_side_remove_tree(base);
        g_free(base);
    }
    g_string_free(s, TRUE);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_preview", run);
}
