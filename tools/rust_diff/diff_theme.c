/* Differential test of theme (tools/rust_difftest.sh src/theme/theme.c),
 * on the frame of gtk_side.h. Run with DIFF_SERIAL=1: both sides use the
 * same config directory (theme.ini, themes/), one after the other.
 *
 * Each round: user themes written (valid ones inheriting a built-in theme
 * or not, dark or light, with colours, an icon set, fonts; broken ones: no
 * [Theme], a bad colour, an unknown parent, a loop), theme.ini written (the
 * current theme among the built-in, the user's and unknown names, or none;
 * fonts valid or not, sizes in range or not), then theme_apply_saved().
 * Then at random: apply_panel_borders() (first round always), sheets
 * added with theme_add_css() (rules on the app's classes with palette roles
 * and font roles; NULL), theme_reload(). Compared each round: what
 * theme_apply_saved() returns, every message (stderr and the log), the
 * palette's CSS defines, the font roles expanded, and for a set of widgets
 * styled by the global sheet (buttons framed and flat, entries, a
 * notebook, labels of the tagbar, file-type icons of each colour, a list
 * row selected, the Vim command line...) their colour, font, size and the
 * render of the whole window.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "theme/theme.h"
#include "theme/palette.h"
#include "theme/fonts.h"
#include "theme/theme_store.h"
#include "gtk_side.h"
#include <glib/gstdio.h>

void c_apply_panel_borders(void);
void c_theme_add_css(const gchar* css);
gboolean c_theme_apply_saved(void);
void c_theme_reload(void);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const BUILTIN[] = {"Dark Modern", "Light Modern", "1970s Phosphor", "2020s Pastel",
                                       "Dark LightRed"};
static const gchar* const ROLES[] = {"bg_window", "bg_bar", "bg_view", "bg_input", "fg", "fg_faint", "accent",
                                     "border", "border_strong", "bg_selected", "icon_red", "icon_blue"};
static const gchar* const FAMILIES[] = {"DejaVu Sans", "DejaVu Sans Mono, monospace", "monospace", "sans-serif",
                                        "No Such Font", "Noto Sans, sans-serif", ""};
static const gchar* const ICON_SETS[] = {"phosphor", "textmode", "default", "nope"};

static gchar* some_color(void) {
    if (gtk_side_pick(8) == 0) return g_strdup("#12345"); /* bad */
    return g_strdup_printf("#%06x", g_rand_int(gtk_side_rnd) & 0xffffff);
}

static void write_fonts(GString* s) {
    g_string_append(s, "[Fonts]\n");
    if (gtk_side_pick(2)) g_string_append_printf(s, "ui=%s\n", GTK_SIDE_SOME(FAMILIES));
    if (gtk_side_pick(2)) g_string_append_printf(s, "ui_size=%d\n", 3 + gtk_side_pick(80));
    if (gtk_side_pick(2)) g_string_append_printf(s, "code=%s\n", GTK_SIDE_SOME(FAMILIES));
    if (gtk_side_pick(3) == 0) g_string_append(s, "code_size=big\n");
    else if (gtk_side_pick(2)) g_string_append_printf(s, "code_size=%d\n", 3 + gtk_side_pick(80));
}

/* The user's themes: Mine 0..n-1; returns how many */
static gint write_themes(const gchar* dir) {
    /* The ones of the round before go */
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* path = g_build_filename(dir, name, NULL);
            g_unlink(path);
            g_free(path);
        }
        g_dir_close(d);
    }
    g_mkdir_with_parents(dir, 0700);
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        GString* s = g_string_new("# a theme of the test\n");
        gint broken = gtk_side_pick(6);
        if (broken != 0) {
            g_string_append_printf(s, "[Theme]\nname=Mine %d\n", i);
        }
        if (gtk_side_pick(2)) {
            const gchar* parent = broken == 1 ? "Nothing Like It"
                                  : broken == 2 ? (i > 0 ? "Mine 0" : "Mine 1")
                                                : GTK_SIDE_SOME(BUILTIN);
            g_string_append_printf(s, "inherits=%s\n", parent);
        }
        if (gtk_side_pick(2)) g_string_append_printf(s, "dark=%s\n", gtk_side_pick(2) ? "true" : "false");
        if (gtk_side_pick(3) == 0) g_string_append_printf(s, "icons=%s\n", GTK_SIDE_SOME(ICON_SETS));
        g_string_append(s, "\n[Colors]\n");
        gint colors = gtk_side_pick(6);
        for (gint k = 0; k < colors; k++) {
            gchar* c = some_color();
            g_string_append_printf(s, "%s=%s\n", GTK_SIDE_SOME(ROLES), c);
            g_free(c);
        }
        if (gtk_side_pick(4) == 0) g_string_append(s, "no_such_role=#000000\n");
        if (gtk_side_pick(3) == 0) write_fonts(s);
        gchar* file = g_strdup_printf("%s/mine-%d.ini", dir, i);
        g_file_set_contents(file, s->str, -1, NULL);
        g_free(file);
        g_string_free(s, TRUE);
    }
    return n;
}

static void write_choice(const gchar* path, gint mine) {
    if (gtk_side_pick(8) == 0) {
        g_unlink(path);
        return;
    }
    GString* s = g_string_new("[Theme]\n");
    gint k = gtk_side_pick(6);
    if (k == 0 && mine > 0) g_string_append_printf(s, "current=Mine %d\n", gtk_side_pick(mine));
    else if (k == 1) g_string_append(s, "current=Gone Theme\n");
    else if (k != 5) g_string_append_printf(s, "current=%s\n", GTK_SIDE_SOME(BUILTIN));
    if (gtk_side_pick(2)) write_fonts(s);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    g_free(dir);
    g_file_set_contents(path, s->str, -1, NULL);
    g_string_free(s, TRUE);
}

/* Sheets a module could add */
static const gchar* const SHEETS[] = {
    ".zoo-extra { color: @accent; background-color: @bg_raised; }\n",
    "button.flat { color: @icon_red; }\n",
    ".tagbar-name { font-family: @font_code; font-size: @size_small; }\n",
    "label.dim-label { color: alpha(@fg, 0.4); }\n",
    "notebook > header { background-color: @bg_selected; }\n",
    "entry { border-color: @border_strong; font-size: @size_title; }\n",
    "this is { not css\n",
    NULL,
};

typedef struct {
    GtkWidget* win;
    GtkWidget* box;
    GPtrArray* zoo; /* widgets whose style is recorded */
} World;

static GtkWidget* zoo_add(World* w, GtkWidget* parent, GtkWidget* child, const gchar* classes) {
    if (classes != NULL) {
        gchar** list = g_strsplit(classes, " ", -1);
        for (gint i = 0; list[i] != NULL; i++) gtk_widget_add_css_class(child, list[i]);
        g_strfreev(list);
    }
    if (GTK_IS_BOX(parent)) gtk_box_append(GTK_BOX(parent), child);
    g_ptr_array_add(w->zoo, child);
    return child;
}

static void build(World* w) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    w->zoo = g_ptr_array_new();
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 640, 520);
    w->box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 2);
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    gtk_box_append(GTK_BOX(w->box), row);
    zoo_add(w, row, gtk_button_new_with_label("Framed"), NULL);
    zoo_add(w, row, gtk_button_new_with_label("Flat"), "flat");
    GtkWidget* off = zoo_add(w, row, gtk_button_new_with_label("Off"), NULL);
    gtk_widget_set_sensitive(off, FALSE);
    zoo_add(w, row, gtk_check_button_new_with_label("Check"), NULL);
    zoo_add(w, row, gtk_label_new("dim"), "dim-label");
    zoo_add(w, row, gtk_label_new("extra"), "zoo-extra");
    GtkWidget* tags = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    gtk_box_append(GTK_BOX(w->box), tags);
    static const gchar* const TAGBAR[] = {"tagbar-function", "tagbar-type", "tagbar-constant", "tagbar-variable",
                                          "tagbar-keyword", "tagbar-strong", "tagbar-detail"};
    for (guint i = 0; i < G_N_ELEMENTS(TAGBAR); i++) {
        gchar* classes = g_strdup_printf("tagbar-name %s", TAGBAR[i]);
        zoo_add(w, tags, gtk_label_new(TAGBAR[i]), classes);
        g_free(classes);
    }
    GtkWidget* icons = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    gtk_box_append(GTK_BOX(w->box), icons);
    static const gchar* const COLORS[] = {"blue", "grey", "green", "orange", "pink", "purple", "red", "yellow",
                                          "ignore"};
    for (guint i = 0; i < G_N_ELEMENTS(COLORS); i++) {
        gchar* classes = g_strdup_printf("file-type-icon ft-%s", COLORS[i]);
        zoo_add(w, icons, gtk_image_new_from_icon_name("text-x-generic-symbolic"), classes);
        g_free(classes);
    }
    GtkWidget* entry = zoo_add(w, w->box, gtk_entry_new(), NULL);
    gtk_editable_set_text(GTK_EDITABLE(entry), "an entry");
    GtkWidget* nb = zoo_add(w, w->box, gtk_notebook_new(), NULL);
    gtk_notebook_append_page(GTK_NOTEBOOK(nb), gtk_label_new("page one"), gtk_label_new("One"));
    gtk_notebook_append_page(GTK_NOTEBOOK(nb), gtk_label_new("page two"), gtk_label_new("Two"));
    GtkWidget* vim = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    zoo_add(w, w->box, vim, "vim-commandline");
    zoo_add(w, vim, gtk_label_new(":"), "vim-commandline-prompt");
    zoo_add(w, vim, gtk_label_new("E486: Pattern not found"), "vim-message-error");
    GtkWidget* emacs = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    zoo_add(w, w->box, emacs, "emacs-minibuffer");
    zoo_add(w, emacs, gtk_label_new("I-search:"), "emacs-minibuffer-prompt");
    GtkWidget* tagbar = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    zoo_add(w, w->box, tagbar, "tagbar");
    zoo_add(w, tagbar, gtk_label_new("Symbols"), "tagbar-title");
    GtkStringList* model = gtk_string_list_new((const gchar* const[]){"alpha", "beta", "gamma", NULL});
    GtkSingleSelection* sel = gtk_single_selection_new(G_LIST_MODEL(model));
    gtk_single_selection_set_selected(sel, 1);
    GtkListItemFactory* factory = gtk_builder_list_item_factory_new_from_bytes(
        NULL, g_bytes_new_static("<interface><template class=\"GtkListItem\"><property name=\"child\"><object "
                                 "class=\"GtkLabel\"><binding name=\"label\"><lookup name=\"string\" "
                                 "type=\"GtkStringObject\"><lookup name=\"item\">GtkListItem</lookup></lookup>"
                                 "</binding></object></property></template></interface>",
                                 sizeof("<interface><template class=\"GtkListItem\"><property name=\"child\"><object "
                                        "class=\"GtkLabel\"><binding name=\"label\"><lookup name=\"string\" "
                                        "type=\"GtkStringObject\"><lookup name=\"item\">GtkListItem</lookup></lookup>"
                                        "</binding></object></property></template></interface>") - 1));
    GtkWidget* list = gtk_list_view_new(GTK_SELECTION_MODEL(sel), factory);
    zoo_add(w, w->box, list, "explorer-list");
    gtk_window_set_child(GTK_WINDOW(w->win), w->box);
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_wait(w->win, 150);
}

static void style_of(GString* s, GtkWidget* w) {
    GdkRGBA c;
    gtk_widget_get_color(w, &c);
    gchar* rgba = gdk_rgba_to_string(&c);
    PangoContext* pc = gtk_widget_get_pango_context(w);
    gchar* font = pango_font_description_to_string(pango_context_get_font_description(pc));
    gint mw, nw, mh, nh;
    gtk_widget_measure(w, GTK_ORIENTATION_HORIZONTAL, -1, &mw, &nw, NULL, NULL);
    gtk_widget_measure(w, GTK_ORIENTATION_VERTICAL, -1, &mh, &nh, NULL, NULL);
    gchar** classes = gtk_widget_get_css_classes(w);
    gchar* cls = g_strjoinv(".", classes);
    g_string_append_printf(s, "%s.%s: %s '%s' %dx%d (%dx%d) at %dx%d\n", G_OBJECT_TYPE_NAME(w), cls, rgba, font, mw,
                           mh, nw, nh, gtk_widget_get_width(w), gtk_widget_get_height(w));
    g_free(cls);
    g_strfreev(classes);
    g_free(font);
    g_free(rgba);
}

static void state(World* w, GString* s) {
    gchar* defines = palette_css_defines();
    g_string_append_printf(s, "defines:\n%s\n", defines);
    g_free(defines);
    gchar* fonts = fonts_expand("@font_ui | @size_normal | @size_small | @size_title | @font_code | @size_code\n");
    g_string_append_printf(s, "fonts: %s", fonts);
    g_free(fonts);
    g_string_append_printf(s, "icon set: %s\n", theme_store_icon_set());
    for (guint i = 0; i < w->zoo->len; i++) style_of(s, g_ptr_array_index(w->zoo, i));
    gchar* render = widget_dump_render(w->box);
    g_string_append_printf(s, "%s\n", render);
    g_free(render);
}

static void run(guint rounds) {
    World w = {0};
    gchar* dir = theme_store_user_dir();
    gchar* choice = theme_store_choice_path();
    gboolean borders = FALSE;
    for (guint round = 0; round < rounds; round++) {
        GString* s = g_string_new(NULL);
        gint mine = write_themes(dir);
        write_choice(choice, mine);
        gboolean dark = CALL(theme_apply_saved)();
        g_string_append_printf(s, "themes %d dark %d\n", mine, dark);
        if (round == 0) build(&w);
        if (!borders || gtk_side_pick(10) == 0) {
            g_string_append(s, "panel borders\n");
            CALL(apply_panel_borders)();
            borders = TRUE;
        }
        gint sheets = gtk_side_pick(3);
        for (gint i = 0; i < sheets; i++) {
            gint k = gtk_side_pick(G_N_ELEMENTS(SHEETS));
            g_string_append_printf(s, "sheet %d\n", k);
            CALL(theme_add_css)(SHEETS[k]);
        }
        if (gtk_side_pick(3)) {
            g_string_append(s, "reload\n");
            CALL(theme_reload)();
        }
        gtk_side_wait(w.win, 60);
        state(&w, s);
        gchar* label = g_strdup_printf("round %u", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_free(s, TRUE);
    }
    gtk_window_destroy(GTK_WINDOW(w.win));
    g_ptr_array_free(w.zoo, TRUE);
    g_free(dir);
    g_free(choice);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "theme", run);
}
