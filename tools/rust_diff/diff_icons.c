/* Differential test of icons (tools/rust_difftest.sh src/theme/icons.c),
 * run with an X server (each side starts its own, below). The old C
 * (c_*) and the Rust each run in a process and an X server of their own
 * (xvfb-run, same seed): the bundled icons' registration, the SVG check
 * and the icon cache are the process's, and both define the GObject type
 * FileTypePaintable. Random steps: icon buttons (tooltip or not), images
 * and labels of theme icons (bundled ones, ones with fallbacks, GTK
 * built-ins, unknown ones), a button's content replaced (image, icon and
 * text, kept in place when it has the same shape, a child of another
 * shape), file-type images and labels (names of every kind, folders),
 * glyph images and labels (known glyphs, bundled Adwaita names, unknown,
 * empty, with '/', NULL), glyph_exists(), paintables of file types and
 * glyphs (drawn), icons put in a text buffer (with a tag or not),
 * LOOKIN_DEBUG_ICONS set or not. Compared after each step: the results,
 * the widget trees, each image's icon names and file-type class, what they
 * draw, the paintables' size, flags and drawing, the buffer's text,
 * paintables and tags, every message logged or printed.
 *
 * usage: run <rounds> <seed> (DIFF_SHOW set: each step's state printed;
 * DIFF_SIDE=0 or 1: that side alone, in this process (with a display), its
 * states written to DIFF_OUT) */
#include "theme/icons.h"
#include "widget_dump.h"

#include <glib/gstdio.h>
#include <stdlib.h>
#include <string.h>

GtkWidget* c_icon_button_new(const gchar* icon_name, const gchar* tooltip);
GtkWidget* c_icon_image_new(const gchar* icon_name);
void c_icon_button_set_content(GtkWidget* button, const gchar* icon_name, const gchar* text);
GtkWidget* c_icon_label_new(const gchar* icon_name, const gchar* text);
GtkWidget* c_file_type_image_new(void);
void c_file_type_image_set(GtkWidget* image, const gchar* name, gboolean is_dir);
void c_glyph_image_set(GtkWidget* image, const gchar* glyph);
GtkWidget* c_glyph_image_new(const gchar* glyph);
GtkWidget* c_glyph_label_new(const gchar* glyph, const gchar* text);
gboolean c_glyph_exists(const gchar* glyph);
GtkWidget* c_file_type_label_new(const gchar* name, const gchar* text);
GdkPaintable* c_file_type_paintable(const gchar* name, gboolean is_dir);
GdkPaintable* c_glyph_paintable(const gchar* glyph);
void c_text_insert_glyph(GtkTextBuffer* buffer, GtkTextIter* it, const gchar* glyph, const gchar* tag);
void c_text_insert_file_icon(GtkTextBuffer* buffer, GtkTextIter* it, const gchar* name, gboolean is_dir,
                             const gchar* tag);

static GRand* rnd;
static guint64 checks, differences;
static GString* log_text;
static gint me; /* 0 the old C, 1 the Rust */
static FILE* out;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.4000s\n  Rust: %.4000s\n", what, round, c, r);
    }
}

static GLogWriterOutput writer(GLogLevelFlags level, const GLogField* fields, gsize n, gpointer data) {
    (void)data;
    for (gsize i = 0; i < n; i++) {
        if (g_strcmp0(fields[i].key, "MESSAGE") == 0) {
            g_string_append_printf(log_text, "[log %d %s]", level & G_LOG_LEVEL_MASK, (const gchar*)fields[i].value);
        }
    }
    return G_LOG_WRITER_HANDLED;
}

static void on_printerr(const gchar* text) {
    g_string_append_printf(log_text, "[printerr %s]", text);
}

static const gchar* const ICONS[] = {
    "folder", "list-add", "view-refresh", "window-close", "user-bookmarks", "document-new", "document-edit", "globe",
    "utilities-terminal", "swap-horizontal", "edit-find", "go-previous", "go-home", "computer", "canvas-select",
    "canvas-crop", "format-text-bold", "format-indent-more", "format-justify-center", "alarm", "input-keyboard",
    "starred", "emoji-food", "edit-delete", "no-such-icon-anywhere", "pan-down", "dialog-warning", "system-run",
    "view-dual", "process-stop", "edit-undo", "cell-run-below",
};

static const gchar* const NAMES[] = {"a.c", "README.md", "x.py", "Makefile", "src", "", "noext", ".gitignore",
                                     "photo.JPG", "notes.org", "data.json", "Cargo.toml", "archive.tar.gz", "日本.txt",
                                     "index.html", ".git", "node_modules", "x.rs"};

static const gchar* const GLYPHS[] = {"folder", "notebook", "trash", "remote", "remote-connected", "computer",
                                      "computer-running", "container", "container-running", "drive-removable",
                                      "drive-optical", "folder-remote", "link", "missing", "home", "root", "canvas",
                                      "image", "note", "tip", "important", "warning", "caution", "author",
                                      "description", "attachment", "unknown", "starred", "emoji-food", "a/b", "",
                                      NULL, "no-such-glyph", "edit-delete", "go-home"};

static const gchar* const TEXTS[] = {NULL, "", "Open", "Files", "日本語", "a <b> & c"};

static const gchar* some(const gchar* const* list, gint n) {
    return list[pick(n)];
}
#define SOME(list) some(list, G_N_ELEMENTS(list))

/* The icon names of image, its file-type class, and its CSS classes */
static void describe_images(GtkWidget* w, GString* s) {
    if (GTK_IS_IMAGE(w)) {
        GIcon* icon = gtk_image_get_gicon(GTK_IMAGE(w));
        gchar* names = icon != NULL ? g_icon_to_string(icon) : g_strdup("(none)");
        g_string_append_printf(s, "image %s ft-class %s;", names,
                               (const gchar*)g_object_get_data(G_OBJECT(w), "ft-class"));
        g_free(names);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        describe_images(c, s);
    }
}

/* Size, flags and drawing of paintable (shown in an image of the window) */
static void describe_paintable(GdkPaintable* p, GtkWidget* holder, GString* s) {
    g_string_append_printf(s, "paintable %s %dx%d flags %d ", G_OBJECT_TYPE_NAME(p) != NULL ? "typed" : "?",
                           gdk_paintable_get_intrinsic_width(p), gdk_paintable_get_intrinsic_height(p),
                           gdk_paintable_get_flags(p));
    GtkWidget* image = gtk_widget_get_first_child(holder);
    gtk_image_set_from_paintable(GTK_IMAGE(image), p);
    gchar* drawn = widget_dump_render(image);
    g_string_append(s, drawn);
    g_free(drawn);
}

static void describe_buffer(GtkTextBuffer* b, GString* s) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    g_string_append(s, "buffer:");
    do {
        gunichar c = gtk_text_iter_get_char(&it);
        if (c == 0) break;
        GdkPaintable* p = gtk_text_iter_get_paintable(&it);
        if (p != NULL) {
            g_string_append_printf(s, "[P%dx%d]", gdk_paintable_get_intrinsic_width(p),
                                   gdk_paintable_get_intrinsic_height(p));
        } else {
            g_string_append_unichar(s, c);
        }
        GSList* tags = gtk_text_iter_get_tags(&it);
        for (GSList* l = tags; l != NULL; l = l->next) {
            gchar* name = NULL;
            g_object_get(l->data, "name", &name, NULL);
            g_string_append_printf(s, "<%s>", name);
            g_free(name);
        }
        g_slist_free(tags);
    } while (gtk_text_iter_forward_char(&it));
    g_string_append_printf(s, " chars %d\n", gtk_text_buffer_get_char_count(b));
}

static void test_one(guint round, GtkWidget* box, GtkWidget* holder, GtkTextBuffer* buffer) {
    gboolean c = me == 0;
    for (gint step = 1 + pick(20); step > 0; step--) {
        gint what = pick(16);
        const gchar* icon = SOME(ICONS);
        const gchar* name = SOME(NAMES);
        const gchar* glyph = SOME(GLYPHS);
        const gchar* text = SOME(TEXTS);
        gboolean is_dir = pick(3) == 0;
        gint shape = pick(6);
        const gchar* tag = pick(2) ? "t" : NULL;
        gint offset = pick(40);
        if (pick(8) == 0) {
            if (pick(2)) g_setenv("LOOKIN_DEBUG_ICONS", "1", TRUE);
            else g_unsetenv("LOOKIN_DEBUG_ICONS");
        }
        g_string_truncate(log_text, 0);
        GString* st = g_string_new(NULL);
        GtkWidget* made = NULL;
        switch (what) {
        case 0: made = (c ? c_icon_button_new : icon_button_new)(icon, text); break;
        case 1: made = (c ? c_icon_image_new : icon_image_new)(icon); break;
        case 2: made = (c ? c_icon_label_new : icon_label_new)(icon, text); break;
        case 3:
        case 4: {
            /* A button's content replaced: shapes of child before */
            made = gtk_button_new();
            switch (shape) {
            case 0: break;
            case 1: gtk_button_set_child(GTK_BUTTON(made), gtk_image_new_from_icon_name("folder-symbolic")); break;
            case 2: gtk_button_set_child(GTK_BUTTON(made), gtk_label_new("x")); break;
            case 3: {
                GtkWidget* b = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
                gtk_box_append(GTK_BOX(b), gtk_image_new());
                gtk_box_append(GTK_BOX(b), gtk_label_new("Files"));
                gtk_button_set_child(GTK_BUTTON(made), b);
                break;
            }
            case 4: {
                GtkWidget* b = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
                gtk_box_append(GTK_BOX(b), gtk_label_new("a"));
                gtk_box_append(GTK_BOX(b), gtk_label_new("b"));
                gtk_button_set_child(GTK_BUTTON(made), b);
                break;
            }
            default: gtk_button_set_child(GTK_BUTTON(made), gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0)); break;
            }
            /* Held: a new child could take its freed address */
            GtkWidget* before = gtk_button_get_child(GTK_BUTTON(made));
            if (before != NULL) g_object_ref(before);
            const gchar* t = pick(2) ? NULL : text; /* icon only half the time */
            (c ? c_icon_button_set_content : icon_button_set_content)(made, icon, t);
            (c ? c_icon_button_set_content : icon_button_set_content)(made, SOME(ICONS), t);
            g_string_append_printf(st, "child kept %d\n", gtk_button_get_child(GTK_BUTTON(made)) == before);
            if (before != NULL) g_object_unref(before);
            break;
        }
        case 5: {
            made = (c ? c_file_type_image_new : file_type_image_new)();
            (c ? c_file_type_image_set : file_type_image_set)(made, name, is_dir);
            if (pick(2)) (c ? c_file_type_image_set : file_type_image_set)(made, SOME(NAMES), pick(2));
            if (pick(2)) (c ? c_glyph_image_set : glyph_image_set)(made, glyph);
            break;
        }
        case 6:
        case 7: {
            made = (c ? c_glyph_image_new : glyph_image_new)(glyph);
            if (pick(2)) (c ? c_glyph_image_set : glyph_image_set)(made, SOME(GLYPHS));
            if (pick(2)) (c ? c_file_type_image_set : file_type_image_set)(made, name, is_dir);
            break;
        }
        case 8: made = (c ? c_glyph_label_new : glyph_label_new)(glyph, text); break;
        case 9: made = (c ? c_file_type_label_new : file_type_label_new)(name, text != NULL ? text : "t"); break;
        case 10:
            g_string_append_printf(st, "exists %d\n", (c ? c_glyph_exists : glyph_exists)(glyph));
            break;
        case 11: {
            GdkPaintable* p = (c ? c_file_type_paintable : file_type_paintable)(name, is_dir);
            describe_paintable(p, holder, st);
            g_object_unref(p);
            break;
        }
        case 12: {
            GdkPaintable* p = (c ? c_glyph_paintable : glyph_paintable)(glyph);
            describe_paintable(p, holder, st);
            g_object_unref(p);
            break;
        }
        case 13:
        case 14: {
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_offset(buffer, &it, offset);
            if (what == 13) (c ? c_text_insert_glyph : text_insert_glyph)(buffer, &it, glyph, tag);
            else (c ? c_text_insert_file_icon : text_insert_file_icon)(buffer, &it, name, is_dir, tag);
            g_string_append_printf(st, "iter at %d\n", gtk_text_iter_get_offset(&it));
            describe_buffer(buffer, st);
            break;
        }
        default:
            gtk_text_buffer_set_text(buffer, "first line\nsecond line\n", -1);
            describe_buffer(buffer, st);
            break;
        }
        if (made != NULL) {
            g_string_append_printf(st, "floating %d\n", g_object_is_floating(made));
            gtk_box_append(GTK_BOX(box), made);
            widget_dump_settle();
            gchar* tree = widget_dump(made);
            g_string_append(st, tree);
            g_free(tree);
            describe_images(made, st);
            gchar* drawn = widget_dump_render(made);
            g_string_append_printf(st, "\n%s\n", drawn);
            g_free(drawn);
            gtk_box_remove(GTK_BOX(box), made);
        }
        g_string_append_printf(st, "logged %s", log_text->str);
        if (g_getenv("DIFF_SHOW") != NULL) g_print("step %d round %u: %s\n", what, round, st->str);
        fprintf(out, "step %d round %u%c%s%c", what, round, 1, st->str, 2);
        fflush(out);
        g_string_free(st, TRUE);
    }
}

static void run_side(gint side, guint rounds, guint32 seed, const gchar* path) {
    me = side;
    out = fopen(path, "w");
    log_text = g_string_new(NULL);
    g_log_set_writer_func(writer, NULL, NULL);
    g_set_printerr_handler(on_printerr);
    if (!widget_dump_init()) {
        g_printerr("no display\n");
        exit(2);
    }
    GtkWidget* top = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    GtkWidget* image = gtk_image_new();
    gtk_image_set_pixel_size(GTK_IMAGE(image), 32);
    gtk_box_append(GTK_BOX(holder), image);
    gtk_box_append(GTK_BOX(top), box);
    gtk_box_append(GTK_BOX(top), holder);
    widget_dump_window(top);
    GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_create_tag(buffer, "t", "pixels-above-lines", 3, NULL);
    rnd = g_rand_new_with_seed(seed);
    g_rand_int(rnd);
    for (guint round = 0; round < rounds; round++) {
        gtk_text_buffer_set_text(buffer, "", -1);
        test_one(round, box, holder, buffer);
    }
    fclose(out);
    exit(0);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (g_getenv("DIFF_SIDE") != NULL) {
        const gchar* to = g_getenv("DIFF_OUT");
        run_side(atoi(g_getenv("DIFF_SIDE")), rounds, (guint32)atoi(argv[2]), to != NULL ? to : "/dev/null");
    }
    gchar* dir = g_dir_make_tmp("diff-icons-XXXXXX", NULL);
    gchar* texts[2];
    for (gint k = 0; k < 2; k++) {
        gchar* path = g_strdup_printf("%s/side%d", dir, k);
        gchar* side = g_strdup_printf("%d", k);
        gchar** env = g_get_environ();
        env = g_environ_setenv(env, "DIFF_SIDE", side, TRUE);
        env = g_environ_setenv(env, "DIFF_OUT", path, TRUE);
        env = g_environ_setenv(env, "XDG_CACHE_HOME", dir, TRUE);
        gchar* args[] = {"xvfb-run", "-a", argv[0], argv[1], argv[2], NULL};
        gint status = 0;
        GError* error = NULL;
        if (!g_spawn_sync(NULL, args, env, G_SPAWN_SEARCH_PATH | G_SPAWN_CHILD_INHERITS_STDIN, NULL, NULL, NULL, NULL,
                          &status, &error)) {
            g_print("side %d not run: %s\n", k, error->message);
            g_clear_error(&error);
        } else if (!g_spawn_check_wait_status(status, NULL)) {
            g_print("side %d ended badly (status %d)\n", k, status);
        }
        g_strfreev(env);
        g_free(side);
        texts[k] = NULL;
        g_file_get_contents(path, &texts[k], NULL, NULL);
        if (texts[k] == NULL) texts[k] = g_strdup("");
        g_unlink(path);
        g_free(path);
    }
    gchar** rec[2] = {g_strsplit(texts[0], "\002", -1), g_strsplit(texts[1], "\002", -1)};
    guint n0 = g_strv_length(rec[0]), n1 = g_strv_length(rec[1]);
    for (guint i = 0; i < MAX(n0, n1); i++) {
        const gchar* a = i < n0 ? rec[0][i] : "(missing)";
        const gchar* b = i < n1 ? rec[1][i] : "(missing)";
        const gchar* sep = strchr(a, 1);
        gchar* label = sep != NULL ? g_strndup(a, (gsize)(sep - a)) : g_strdup("record");
        same(label, i, a, b);
        g_free(label);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) g_printerr("%s not removed\n", dir);
    g_free(cmd);
    return differences == 0 ? 0 : 1;
}
