/* The C of src/debug/debug_config_view.c before its port to Rust (b8a9fb1b,
 * the port's parent), with one C bug cut off as the port does: the Python
 * scripts suggested were sorted with g_strcmp0() on the array's slots
 * (the bytes of the pointers, an order of the heap), now by their names
 * (compare_names()). Nothing else changed. For
 * tools/rust_diff/diff_debug_config_view.c (docs/rust-port-status.md). */
#include "debug/debug_config_view.h"
#include "code/code_index.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/folder_complete.h"
#include "core/i18n.h"
#include "core/vfs.h"
#include "debug/debug_launch.h"
#include "editor/editor.h"
#include "jupyter/ipynb_python.h"
#include "theme/theme.h"
#include "widgets/path_suggest.h"

#include <string.h>

#define SAVE_DELAY_MS 600
#define VIEW_KEY "lookin-debug-config-view"
#define MAX_FOUND 30

static DebugConfigStore* store;
static guint save_source;
static AppData* save_app; /* for the notice of a failure */

static gboolean save_now(gpointer data);

void debug_config_view_set_store(DebugConfigStore* s) {
    if (save_source != 0) { /* the changes written first */
        g_source_remove(save_source);
        save_now(NULL);
    }
    store = s;
}

typedef enum {
    FIELD_PROGRAM,
    FIELD_MODULE,
    FIELD_ARGS,
    FIELD_CWD,
    FIELD_ENV,
    FIELD_PYTHON,
    N_FIELDS
} Field;

typedef struct {
    AppData* app;
    GtkWidget* expander;
    GtkWidget* title;           /* the expander's label */
    GtkWidget* empty;           /* why there is no configuration */
    GtkWidget* grid;
    GtkWidget* labels[N_FIELDS];
    GtkWidget* entries[N_FIELDS];
    GtkWidget* stop_on_entry;
    GtkWidget* build_first;
    GtkWidget* just_my_code;
    gchar* root;                /* the project shown, or NULL */
    DebugKind kind;
    GPtrArray* programs;        /* suggestions of the program field (field texts) */
    GPtrArray* pythons;         /* of the Python field */
    gboolean loading;           /* the fields set from the configuration */
} View;

/* --- Saving --- */

static gboolean save_now(gpointer data) {
    (void)data;
    save_source = 0;
    GError* err = NULL;
    if (store != NULL && !debug_config_store_save(store, &err)) {
        gchar* text = g_strdup_printf(_("The debug configuration was not saved: %s"), err->message);
        if (save_app != NULL) app_notice(save_app, text, FALSE);
        g_free(text);
        g_error_free(err);
    }
    return G_SOURCE_REMOVE;
}

static void save_soon(View* v) {
    save_app = v->app;
    if (save_source != 0) g_source_remove(save_source);
    save_source = g_timeout_add(SAVE_DELAY_MS, save_now, NULL);
}

static void save_pending(void) {
    if (save_source == 0) return;
    g_source_remove(save_source);
    save_now(NULL);
}

static DebugConfig* config_of(View* v) {
    return store != NULL && v->root != NULL ? debug_config_store_get(store, v->root) : NULL;
}

static gchar** field_slot(DebugConfig* c, Field f) {
    switch (f) {
    case FIELD_PROGRAM: return &c->program;
    case FIELD_MODULE: return &c->module;
    case FIELD_ARGS: return &c->args;
    case FIELD_CWD: return &c->cwd;
    case FIELD_ENV: return &c->env;
    case FIELD_PYTHON: return &c->python;
    default: return NULL;
    }
}

/* The field's text can be used (its quotes close, its pairs are pairs) */
static gboolean field_valid(Field f, const gchar* text) {
    GError* err = NULL;
    gchar** v = f == FIELD_ARGS ? debug_config_split_args(text, &err)
              : f == FIELD_ENV  ? debug_config_split_env(text, &err)
                                : NULL;
    if (err != NULL) g_error_free(err);
    gboolean ok = (f != FIELD_ARGS && f != FIELD_ENV) || v != NULL;
    g_strfreev(v);
    return ok;
}

static void on_entry_changed(GtkEditable* entry, gpointer data) {
    View* v = data;
    Field f = (Field)GPOINTER_TO_INT(g_object_get_data(G_OBJECT(entry), "debug-field"));
    const gchar* text = gtk_editable_get_text(entry);
    if (field_valid(f, text)) {
        gtk_widget_remove_css_class(GTK_WIDGET(entry), "error");
    } else {
        gtk_widget_add_css_class(GTK_WIDGET(entry), "error");
    }
    DebugConfig* c = v->loading ? NULL : config_of(v);
    if (c == NULL) return;
    gchar** slot = field_slot(c, f);
    if (g_strcmp0(*slot, text) == 0) return;
    g_free(*slot);
    *slot = g_strdup(text);
    if (f == FIELD_MODULE) {
        /* A module is run instead of the script */
        gtk_widget_set_sensitive(v->entries[FIELD_PROGRAM], text[0] == '\0');
    }
    save_soon(v);
}

static void on_check_toggled(GtkCheckButton* check, gpointer data) {
    View* v = data;
    DebugConfig* c = v->loading ? NULL : config_of(v);
    if (c == NULL) return;
    gboolean on = gtk_check_button_get_active(check);
    if (GTK_WIDGET(check) == v->stop_on_entry) c->stop_on_entry = on;
    else if (GTK_WIDGET(check) == v->build_first) c->build_first = on;
    else if (GTK_WIDGET(check) == v->just_my_code) c->just_my_code = on;
    save_soon(v);
}

/* --- Suggestions --- */

/* The texts of found for text: all of them for no text, those going on
 * from a path typed, else those holding it */
static void add_found(const gchar* text, gboolean is_path, GPtrArray* out, GPtrArray* found) {
    gchar* needle = g_utf8_casefold(text, -1);
    for (guint i = 0; found != NULL && i < found->len; i++) {
        const gchar* item = g_ptr_array_index(found, i);
        gboolean show;
        if (text[0] == '\0') {
            show = TRUE;
        } else if (is_path) {
            show = g_str_has_prefix(item, text) && strcmp(item, text) != 0;
        } else {
            gchar* hay = g_utf8_casefold(item, -1);
            show = strstr(hay, needle) != NULL;
            g_free(hay);
        }
        if (show && out->len < PATH_SUGGEST_MAX) g_ptr_array_add(out, g_strdup(item));
    }
    g_free(needle);
}

/* A path shown relative to root when it is in it, else with ~ */
static gchar* shown_path(const gchar* root, const gchar* path) {
    gsize n = root != NULL ? strlen(root) : 0;
    if (n > 0 && strncmp(path, root, n) == 0 && path[n] == G_DIR_SEPARATOR) return g_strdup(path + n + 1);
    return folder_complete_tilde(path, g_get_home_dir());
}

static gint compare_names(gconstpointer a, gconstpointer b) {
    return g_strcmp0(*(const gchar* const*)a, *(const gchar* const*)b);
}

/* The scripts of the project's folder (not recursive), for a Python program */
static GPtrArray* python_scripts(const gchar* root) {
    GPtrArray* out = g_ptr_array_new_with_free_func(g_free);
    GDir* d = g_dir_open(root, 0, NULL);
    const gchar* name;
    while (d != NULL && (name = g_dir_read_name(d)) != NULL && out->len < MAX_FOUND) {
        if (name[0] != '.' && g_str_has_suffix(name, ".py")) g_ptr_array_add(out, g_strdup(name));
    }
    if (d != NULL) g_dir_close(d);
    g_ptr_array_sort(out, compare_names);
    return out;
}

static void on_program_extra(const gchar* text, gboolean is_path, GPtrArray* out, gpointer data) {
    View* v = data;
    if (v->root == NULL) return;
    if (v->programs == NULL) {
        if (v->kind == DEBUG_KIND_PYTHON) {
            v->programs = python_scripts(v->root);
        } else {
            GPtrArray* found = debug_launch_programs(v->root, MAX_FOUND);
            v->programs = g_ptr_array_new_with_free_func(g_free);
            for (guint i = 0; i < found->len; i++) {
                g_ptr_array_add(v->programs, shown_path(v->root, g_ptr_array_index(found, i)));
            }
            g_ptr_array_unref(found);
        }
    }
    add_found(text, is_path, out, v->programs);
}

static gchar* choices_file(void) {
    gchar* dir = app_config_dir();
    gchar* file = g_build_filename(dir, "jupyter.ini", NULL);
    g_free(dir);
    return file;
}

static void on_python_extra(const gchar* text, gboolean is_path, GPtrArray* out, gpointer data) {
    View* v = data;
    if (v->root == NULL) return;
    if (v->pythons == NULL) {
        const gchar* home = g_get_home_dir();
        GPtrArray* found = ipynb_python_found(v->root, home, g_getenv("PATH"));
        v->pythons = g_ptr_array_new_with_free_func(g_free);
        for (guint i = 0; i < found->len; i++) {
            g_ptr_array_add(v->pythons, shown_path(v->root, g_ptr_array_index(found, i)));
        }
        g_ptr_array_unref(found);
    }
    add_found(text, is_path, out, v->pythons);
}

/* --- Showing a project --- */

static void set_text(GtkWidget* entry, const gchar* text) {
    if (g_strcmp0(gtk_editable_get_text(GTK_EDITABLE(entry)), text) != 0) {
        gtk_editable_set_text(GTK_EDITABLE(entry), text);
    }
}

static void show_field(View* v, Field f, gboolean shown) {
    gtk_widget_set_visible(v->labels[f], shown);
    gtk_widget_set_visible(v->entries[f], shown);
}

/* The Python a Python program would get with no Python configured */
static gchar* automatic_python(View* v, const gchar* file) {
    gchar* dir = g_path_get_dirname(file);
    gchar* choices = choices_file();
    gchar* python = debug_launch_python(NULL, v->root, dir, choices, g_find_program_in_path);
    g_free(choices);
    g_free(dir);
    gchar* shown = python != NULL ? shown_path(v->root, python) : g_strdup("python3");
    g_free(python);
    return shown;
}

static void show_empty(View* v, const gchar* why) {
    save_pending();
    g_clear_pointer(&v->root, g_free);
    gtk_label_set_text(GTK_LABEL(v->empty), why);
    gtk_widget_set_visible(v->empty, TRUE);
    gtk_widget_set_visible(v->grid, FALSE);
    gchar* markup = g_markup_printf_escaped("<b>%s</b>", _("Configuration"));
    gtk_label_set_markup(GTK_LABEL(v->title), markup);
    g_free(markup);
}

static void refresh(View* v) {
    EditorTab* tab = editor_current_tab(v->app);
    if (tab == NULL || tab->path == NULL) {
        show_empty(v, _("Open a file of the program to debug: its project's configuration shows here."));
        return;
    }
    if (vfs_is_remote(tab->path)) {
        show_empty(v, _("Debugging on a remote machine is not supported yet"));
        return;
    }
    DebugKind kind = debug_launch_kind(tab->path);
    if (kind == DEBUG_KIND_NONE) {
        show_empty(v, _("No debugger for this kind of file"));
        return;
    }
    gchar* root = code_index_project_root(tab->path);
    if (root == NULL || store == NULL) {
        g_free(root);
        show_empty(v, _("Open a file of the program to debug: its project's configuration shows here."));
        return;
    }
    if (g_strcmp0(root, v->root) != 0 || kind != v->kind) {
        save_pending();
        g_clear_pointer(&v->programs, g_ptr_array_unref);
        g_clear_pointer(&v->pythons, g_ptr_array_unref);
    }
    g_free(v->root);
    v->root = root;
    v->kind = kind;
    gboolean python = kind == DEBUG_KIND_PYTHON;
    DebugConfig* c = debug_config_store_get(store, root);

    gchar* base = g_path_get_basename(root);
    gchar* markup = g_markup_printf_escaped("<b>%s</b>  %s", _("Configuration"), base);
    gtk_label_set_markup(GTK_LABEL(v->title), markup);
    gtk_widget_set_tooltip_text(v->title, root);
    g_free(markup);
    g_free(base);

    v->loading = TRUE;
    for (gint f = 0; f < N_FIELDS; f++) set_text(v->entries[f], *field_slot(c, (Field)f));
    gtk_check_button_set_active(GTK_CHECK_BUTTON(v->stop_on_entry), c->stop_on_entry);
    gtk_check_button_set_active(GTK_CHECK_BUTTON(v->build_first), c->build_first);
    gtk_check_button_set_active(GTK_CHECK_BUTTON(v->just_my_code), c->just_my_code);
    v->loading = FALSE;

    gtk_label_set_text(GTK_LABEL(v->labels[FIELD_PROGRAM]), python ? _("Script") : _("Program"));
    gchar* file = g_path_get_basename(tab->path);
    gchar* placeholder = python ? g_strdup_printf(_("The file of the tab (%s)"), file)
                                : g_strdup(_("Asked at the first F5"));
    gtk_entry_set_placeholder_text(GTK_ENTRY(v->entries[FIELD_PROGRAM]), placeholder);
    g_free(placeholder);
    g_free(file);
    gtk_widget_set_sensitive(v->entries[FIELD_PROGRAM], !python || c->module[0] == '\0');
    if (python) {
        gchar* auto_python = automatic_python(v, tab->path);
        gchar* text = g_strdup_printf(_("Automatic (%s)"), auto_python);
        gtk_entry_set_placeholder_text(GTK_ENTRY(v->entries[FIELD_PYTHON]), text);
        g_free(text);
        g_free(auto_python);
    }
    show_field(v, FIELD_MODULE, python);
    show_field(v, FIELD_PYTHON, python);
    gtk_widget_set_visible(v->build_first, !python);
    gtk_widget_set_visible(v->just_my_code, python);
    gtk_widget_set_visible(v->empty, FALSE);
    gtk_widget_set_visible(v->grid, TRUE);
}

void debug_config_view_refresh(GtkWidget* view) {
    View* v = view != NULL ? g_object_get_data(G_OBJECT(view), VIEW_KEY) : NULL;
    if (v != NULL) refresh(v);
}

static void on_expanded(GObject* expander, GParamSpec* pspec, gpointer data) {
    (void)pspec;
    if (gtk_expander_get_expanded(GTK_EXPANDER(expander))) refresh(data);
}

static void on_map(GtkWidget* widget, gpointer data) {
    (void)widget;
    refresh(data);
}

static void view_free(gpointer data) {
    View* v = data;
    save_pending();
    g_free(v->root);
    if (v->programs != NULL) g_ptr_array_unref(v->programs);
    if (v->pythons != NULL) g_ptr_array_unref(v->pythons);
    g_free(v);
}

/* --- Building --- */

static void ensure_css(void) {
    static gboolean done = FALSE;
    if (done) return;
    done = TRUE;
    theme_add_css(".debug-config { padding: 2px 8px 6px 8px; }"
                  ".debug-config entry { font-family: @font_code; }");
}

static GtkWidget* add_field(View* v, Field f, gint row, const gchar* label, const gchar* placeholder,
                            const gchar* tooltip) {
    GtkWidget* l = gtk_label_new(label); /* no mnemonic: Alt+letter is the window's */
    gtk_label_set_xalign(GTK_LABEL(l), 0.0f);
    GtkWidget* e = gtk_entry_new();
    gtk_widget_set_hexpand(e, TRUE);
    if (placeholder != NULL) gtk_entry_set_placeholder_text(GTK_ENTRY(e), placeholder);
    if (tooltip != NULL) gtk_widget_set_tooltip_text(e, tooltip);
    g_object_set_data(G_OBJECT(e), "debug-field", GINT_TO_POINTER(f));
    g_signal_connect(e, "changed", G_CALLBACK(on_entry_changed), v);
    gtk_grid_attach(GTK_GRID(v->grid), l, 0, row, 1, 1);
    gtk_grid_attach(GTK_GRID(v->grid), e, 1, row, 1, 1);
    v->labels[f] = l;
    v->entries[f] = e;
    return e;
}

static GtkWidget* add_check(View* v, GtkWidget* box, const gchar* label, const gchar* tooltip) {
    GtkWidget* c = gtk_check_button_new_with_label(label);
    gtk_widget_set_tooltip_text(c, tooltip);
    g_signal_connect(c, "toggled", G_CALLBACK(on_check_toggled), v);
    gtk_box_append(GTK_BOX(box), c);
    return c;
}

GtkWidget* debug_config_view_new(AppData* app) {
    ensure_css();
    View* v = g_new0(View, 1);
    v->app = app;
    v->kind = DEBUG_KIND_NONE;
    v->expander = gtk_expander_new(NULL);
    gtk_widget_add_css_class(v->expander, "debug-config");
    v->title = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(v->title), 0.0f);
    gtk_label_set_ellipsize(GTK_LABEL(v->title), PANGO_ELLIPSIZE_END);
    gtk_expander_set_label_widget(GTK_EXPANDER(v->expander), v->title);

    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 6);
    gtk_widget_set_margin_top(box, 6);
    v->empty = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(v->empty), 0.0f);
    gtk_label_set_wrap(GTK_LABEL(v->empty), TRUE);
    gtk_widget_add_css_class(v->empty, "dim-label");
    gtk_box_append(GTK_BOX(box), v->empty);

    v->grid = gtk_grid_new();
    gtk_grid_set_row_spacing(GTK_GRID(v->grid), 4);
    gtk_grid_set_column_spacing(GTK_GRID(v->grid), 10);
    GtkWidget* program = add_field(v, FIELD_PROGRAM, 0, _("Program"), NULL,
                                   _("Relative to the project folder or absolute"));
    path_suggest_attach(program, PATH_SUGGEST_PROGRAMS);
    path_suggest_set_extra(program, on_program_extra, v);
    add_field(v, FIELD_MODULE, 1, _("Module"), _("None: the script runs"),
              _("Run as python -m module, in place of the script"));
    add_field(v, FIELD_ARGS, 2, _("Arguments"), _("None"), _("Split as a shell would split them"));
    GtkWidget* cwd = add_field(v, FIELD_CWD, 3, _("Folder"), _("The project folder"),
                               _("The folder the program runs in"));
    path_suggest_attach(cwd, PATH_SUGGEST_FOLDERS);
    add_field(v, FIELD_ENV, 4, _("Environment"), "NAME=value NAME2=\"a b\"",
              _("Variables set for the program, NAME=value pairs split as a shell would split them"));
    GtkWidget* python = add_field(v, FIELD_PYTHON, 5, _("Python"), NULL,
                                  _("The Python that runs the program: a path, a virtual environment's folder "
                                    "or a name in the PATH"));
    path_suggest_attach(python, PATH_SUGGEST_PROGRAMS);
    path_suggest_set_extra(python, on_python_extra, v);

    GtkWidget* checks = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
    v->stop_on_entry = add_check(v, checks, _("Stop at Entry"), _("Pause at the start of the program"));
    v->build_first = add_check(v, checks, _("Build First"), _("Run the project's task (F7) before debugging"));
    v->just_my_code = add_check(v, checks, _("Just My Code"),
                                _("Do not step into the libraries and the standard library"));
    gtk_grid_attach(GTK_GRID(v->grid), checks, 1, 6, 1, 1);
    GtkWidget* note = gtk_label_new(_("Kept for the project; the next start (F5) uses it."));
    gtk_label_set_xalign(GTK_LABEL(note), 0.0f);
    gtk_label_set_wrap(GTK_LABEL(note), TRUE);
    gtk_widget_add_css_class(note, "dim-label");
    gtk_grid_attach(GTK_GRID(v->grid), note, 1, 7, 1, 1);
    gtk_box_append(GTK_BOX(box), v->grid);
    gtk_expander_set_child(GTK_EXPANDER(v->expander), box);

    g_object_set_data_full(G_OBJECT(v->expander), VIEW_KEY, v, view_free);
    g_signal_connect(v->expander, "notify::expanded", G_CALLBACK(on_expanded), v);
    g_signal_connect(v->expander, "map", G_CALLBACK(on_map), v);
    show_empty(v, "");
    return v->expander;
}
