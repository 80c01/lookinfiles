/* Differential test of ipynb_run (tools/rust_difftest.sh
 * src/jupyter/ipynb_run.c, with EXTRA_CFLAGS of the renames below,
 * EXTRA_OBJS the Jupyter resource (build/jupyter_resources.o) and the
 * --wrap= of EXTRA_LDFLAGS), on the frame of gtk_side.h and ipynb_side.h.
 *
 * The kernel is real (ipynb_kernel.h), its bridge
 * tools/rust_diff/fake_ipynb_run_bridge.sh installed as the Python of the
 * notebook's virtual environment (the side's folder/.venv): what it does
 * only depends on the commands it gets, each cell's code saying what that
 * cell does (outputs, errors, clear_output, running until interrupted,
 * asking for a line, the kernel dying, the bridge exiting...), and files
 * beside it how the kernel starts and which kernels are installed. The
 * functions of ipynb_tab.c are wrapped and log (refresh_cell as the set of
 * cells shown again, refresh_time not at all: the ticks of a running cell
 * follow the clock), remote_path_locate() answers a local folder,
 * g_get_user_config_dir() a folder of the side's own (jupyter.ini). Each
 * round: a tab over one of the notebooks of ipynb_side.h, code cells added
 * and their code drawn, the side's run bar and input row, a start and a
 * list mode. Random steps: run a cell (any index), run_range, run_from,
 * run_advance, the Run All / Interrupt / Restart buttons (when sensitive),
 * a line typed in the input row and Enter, a cell's code drawn again, the
 * kernel menu opened (the kernels listed) then one of its items clicked
 * (half the time often the Python Interpreter item, the list often
 * empty; the other half with a kernel on, the kernels listed, the kernel
 * already chosen when listed; the list waited for, at most 5 s)
 * (another kernel, the same, Python Interpreter… with its dialog answered:
 * empty, relative, a folder, a program, the same, then Use, Cancel or
 * Escape), the modes changed, a cell removed, run_stop, the bridge's
 * resource removed or put back, a wait. Compared after each step (once
 * still): the calls logged, the notebook (outputs, counts) and the tab's
 * kernel fields, each cell's run state and text (each run of digits one
 * #), the cells running, a refresh pending (not the ticking of a run's
 * time: it stops at a tick after the run), the kernel's state, the status bar's label
 * (text, class, tooltip), the buttons' sensitivity, the kernel menu and
 * the input row (widget trees), the dialogs shown; the side's folder
 * masked; every message logged but GTK's one for each frame drawn.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"
#include "core/remote_path.h"
#include "jupyter/ipynb_kernel.h"
#include "widgets/dialog.h"

GtkWidget* c_ipynb_run_bar(IpynbTab* t, GtkWidget* bar);
GtkWidget* c_ipynb_run_input_row_new(IpynbTab* t);
void c_ipynb_run_cell(IpynbTab* t, guint index);
void c_ipynb_run_range(IpynbTab* t, guint index);
void c_ipynb_run_from(IpynbTab* t, guint index);
void c_ipynb_run_advance(IpynbTab* t);
IpynbRunState c_ipynb_run_state(IpynbTab* t, guint index, gchar** text);
void c_ipynb_run_stop(IpynbTab* t);
GResource* jupyter_get_resource(void);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* side_dir;
static gchar* config_dir;
static GtkWidget* win;
static GHashTable* refreshed; /* the cells shown again since the last record */

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** a = g_strsplit(text, side_dir, -1);
    gchar* b = g_strjoinv("$DIR", a);
    g_strfreev(a);
    return b;
}

const gchar* __wrap_g_get_user_config_dir(void) {
    return config_dir;
}

gboolean __wrap_remote_path_locate(AppData* app, const gchar* path, SshTarget* target, gchar** remote, gchar** machine) {
    (void)app;
    (void)target;
    (void)remote;
    (void)machine;
    gchar* m = masked(path);
    IPYNB_LOG("locate(%s) ", m);
    g_free(m);
    return FALSE;
}

void __wrap_ipynb_tab_refresh_time(IpynbTab* t, guint index) {
    (void)t;
    (void)index;
}

void __wrap_ipynb_tab_refresh_cell(IpynbTab* t, guint index) {
    (void)t;
    g_hash_table_add(refreshed, GUINT_TO_POINTER(index + 1));
}

void __wrap_ipynb_tab_update_info(IpynbTab* t) {
    (void)t;
    IPYNB_LOG("update_info ");
}

void __wrap_ipynb_tab_set_status(IpynbTab* t, const gchar* text, gboolean error) {
    (void)t;
    gchar* m = masked(text);
    IPYNB_LOG("status(%s, %d) ", m, error);
    g_free(m);
}

void __wrap_ipynb_tab_render_cell(IpynbTab* t, guint index) {
    (void)t;
    IPYNB_LOG("render(%u) ", index);
}

void __wrap_ipynb_tab_rebuild_cells(IpynbTab* t) {
    (void)t;
    IPYNB_LOG("rebuild ");
}

void __wrap_ipynb_tab_insert_cell(IpynbTab* t, guint at, IpynbCellType type) {
    IPYNB_LOG("insert(%u, %d) ", at, type);
    ipynb_doc_insert_cell(t->doc, at, type);
    ipynb_side_build_cells(t);
}

void __wrap_ipynb_tab_focus_cell(IpynbTab* t, guint index) {
    IPYNB_LOG("focus(%u) ", index);
    if (index < t->views->len) t->current = index;
}

static const gchar* const CODES[] = {"out", "out", "out", "err", "result", "clear", "cwait", "slow", "slow", "ask",
                                     "pass", "die", "exit", "cmd", "abort", "bad"};
static const gchar* const STARTS[] = {"ok", "ok", "ok", "ok", "ok", "ok", "other", "no-kernel", "no-jupyter",
                                      "no-jupyter-venv", "exit", "silent"};
static const gchar* const LISTS[] = {"ok", "ok", "ok", "empty", "no-jupyter", "no-jupyter-venv", "exited", "silent"};

static void write_mode(const gchar* name, const gchar* value) {
    gchar* path = g_build_filename(side_dir, ".venv", "bin", name, NULL);
    g_file_set_contents(path, value, -1, NULL);
    g_free(path);
}

/* The side's folder: the virtual environment with the fake bridge as its Python */
static void make_venv(void) {
    gtk_side_remove_tree(side_dir);
    gchar* lib = g_build_filename(side_dir, ".venv", "lib", "python3.12", "site-packages", "jupyter_client", NULL);
    g_mkdir_with_parents(lib, 0700);
    g_free(lib);
    gchar* bin = g_build_filename(side_dir, ".venv", "bin", NULL);
    g_mkdir_with_parents(bin, 0700);
    gchar* cfg = g_build_filename(side_dir, ".venv", "pyvenv.cfg", NULL);
    g_file_set_contents(cfg, "home = /usr/bin\n", -1, NULL);
    g_free(cfg);
    gchar* here = g_path_get_dirname(__FILE__);
    gchar* script = g_build_filename(here, "fake_ipynb_run_bridge.sh", NULL);
    gchar* text = NULL;
    if (!g_file_get_contents(script, &text, NULL, NULL)) g_error("no %s", script);
    gchar* python = g_build_filename(bin, "python", NULL);
    g_file_set_contents(python, text, -1, NULL);
    g_chmod(python, 0755);
    g_free(python);
    g_free(text);
    g_free(script);
    g_free(here);
    g_free(bin);
    g_mkdir_with_parents(config_dir, 0700);
}

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

/* --- The Python dialog --- */

static GString* events;
static gint dialogs_left;

static GtkWidget* top_dialog(void) {
    GtkWidget* found = NULL;
    GtkWidget* overlay = gtk_window_get_child(GTK_WINDOW(win));
    for (GtkWidget* c = gtk_widget_get_first_child(overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* d = find_type(c, APP_TYPE_DIALOG);
        if (d != NULL) found = d;
    }
    return found;
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = top_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = ipynb_side_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "[dialog\n%s", m);
    g_free(m);
    g_free(dump);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (entry != NULL) {
        m = masked(gtk_editable_get_text(GTK_EDITABLE(entry)));
        g_string_append_printf(events, " entry '%s'", m);
        g_free(m);
        gint what = gtk_side_pick(8);
        gchar* typed = what == 0   ? g_strdup("")
                     : what == 1   ? g_strdup("python3")
                     : what == 2   ? g_strdup(side_dir)
                     : what == 3   ? g_strdup("  ~/nothing/python ")
                     : what == 4   ? g_strdup("/nonexistent/python")
                     : what == 5   ? NULL
                                   : g_build_filename(side_dir, ".venv", "bin", "python", NULL);
        if (typed != NULL) {
            gtk_editable_set_text(GTK_EDITABLE(entry), typed);
            m = masked(typed);
            g_string_append_printf(events, " typed '%s'", m);
            g_free(m);
            g_free(typed);
        }
    }
    gint answer = --dialogs_left <= 0 ? 1 : gtk_side_pick(5);
    g_string_append_printf(events, " answer %d]", answer);
    if (answer == 1) {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    } else if (answer == 2) {
        app_dialog_dismiss_top(GTK_WINDOW(win));
    } else {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    }
    return G_SOURCE_CONTINUE;
}

/* --- State --- */

static gint key_index(IpynbTab* t, guint key) {
    return key != 0 ? ipynb_doc_find_cell(t->doc, key) : -2;
}

static gchar* digits_masked(const gchar* text) {
    GString* s = g_string_new(NULL);
    for (const gchar* p = text; p != NULL && *p != '\0'; p++) {
        /* A run of digits: one # (a slow cell may pass 10 s on one side) */
        if (!g_ascii_isdigit(*p)) {
            g_string_append_c(s, *p);
        } else if (p == text || !g_ascii_isdigit(p[-1])) {
            g_string_append_c(s, '#');
        }
    }
    return g_string_free(s, FALSE);
}

/* GTK's debug message of each frame drawn with a symbolic icon: their
 * count is the frames' */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

static void record(const gchar* label, const gchar* text) {
    drop_frame_messages();
    gtk_side_record(label, text);
}

/* The kernels listed (a Python started for it: slow on a busy machine) */
static void wait_list(IpynbTab* t, GtkWidget* win) {
    for (gint i = 0; i < 100 && t->list_cancel != NULL; i++) gtk_side_wait(win, 50);
}

static gchar* state_text(gpointer data) {
    IpynbTab* t = data;
    GString* s = g_string_new(NULL);
    GString* tab = g_string_new(NULL);
    ipynb_side_tab_state(t, tab);
    gchar* m = masked(tab->str);
    g_string_append(s, m);
    g_free(m);
    g_string_free(tab, TRUE);
    g_string_append(s, "cells");
    for (guint i = 0; i < ipynb_doc_n_cells(t->doc); i++) {
        gchar* text = NULL;
        IpynbRunState st = CALL(ipynb_run_state)(t, i, &text);
        gchar* d = digits_masked(text);
        g_string_append_printf(s, " %u:%d[%s]%s", i, st, text != NULL ? d : "(null)",
                               g_hash_table_contains(t->running, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, i))) ? "R" : "");
        g_free(d);
        g_free(text);
    }
    g_string_append_printf(s, "\nrunning %u stale %u clear_wait %d timings %d refresh %d list %d\n",
                           g_hash_table_size(t->running), t->stale != NULL ? g_hash_table_size(t->stale) : 0,
                           key_index(t, t->clear_wait), t->timings != NULL ? (gint)g_hash_table_size(t->timings) : -1,
                           t->refresh_source != 0, t->list_cancel != NULL);
    gchar* error = masked(t->kernel_error);
    gchar* details = masked(t->kernel_details);
    g_string_append_printf(s, "kernel %d host %s python %s env %s error %s details %s\n",
                           t->kernel != NULL ? (gint)ipynb_kernel_get_state(t->kernel) : -1,
                           t->kernel_host != NULL ? t->kernel_host : "(null)",
                           t->kernel_python != NULL ? t->kernel_python : "(null)",
                           t->kernel_env != NULL ? t->kernel_env : "(null)", error, details);
    g_free(error);
    g_free(details);
    gchar* tip = masked(gtk_widget_get_tooltip_text(t->kernel_state));
    g_string_append_printf(s, "label [%s] error %d tip [%s] interrupt %d restart %d\n",
                           gtk_label_get_text(GTK_LABEL(t->kernel_state)),
                           gtk_widget_has_css_class(t->kernel_state, "ipynb-error"), tip,
                           gtk_widget_get_sensitive(t->interrupt_button), gtk_widget_get_sensitive(t->restart_button));
    g_free(tip);
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    g_string_append_printf(s, "focus input %d password %d\n", focus != NULL && focus == t->input_entry,
                           focus != NULL && gtk_widget_is_ancestor(focus, t->input_password));
    gchar* dump = ipynb_side_dump(t->input_row);
    g_string_append(s, dump);
    g_free(dump);
    dump = ipynb_side_dump(t->kernel_menu);
    m = masked(dump);
    g_string_append(s, m);
    g_free(m);
    g_free(dump);
    return g_string_free(s, FALSE);
}

static gint compare_uint(gconstpointer a, gconstpointer b) {
    guint x = *(const guint*)a, y = *(const guint*)b;
    return x < y ? -1 : x > y;
}

static void state(IpynbTab* t, GString* s) {
    gchar* text = state_text(t);
    g_string_append(s, text);
    g_free(text);
    GList* keys = g_hash_table_get_keys(refreshed);
    GArray* sorted = g_array_new(FALSE, FALSE, sizeof(guint));
    for (GList* l = keys; l != NULL; l = l->next) {
        guint k = GPOINTER_TO_UINT(l->data) - 1;
        g_array_append_val(sorted, k);
    }
    g_list_free(keys);
    g_array_sort(sorted, compare_uint);
    g_string_append(s, "refreshed");
    for (guint i = 0; i < sorted->len; i++) g_string_append_printf(s, " %u", g_array_index(sorted, guint, i));
    g_array_unref(sorted);
    g_hash_table_remove_all(refreshed);
    gchar* m = masked(ipynb_calls->str);
    g_string_append_printf(s, "\ncalls: %s\n", m);
    g_free(m);
    g_string_truncate(ipynb_calls, 0);
    m = masked(events->str);
    g_string_append_printf(s, "events %s\n", m);
    g_free(m);
    g_string_truncate(events, 0);
    m = masked(gtk_side_log->str);
    g_string_assign(gtk_side_log, m);
    g_free(m);
    /* The save after a change: not this test's */
    g_string_append_printf(s, "save pending %d\n", t->save_source != 0);
    if (t->save_source != 0) g_source_remove(t->save_source);
    t->save_source = 0;
}

static void click(GtkWidget* button, GString* s, const gchar* name) {
    g_string_append_printf(s, "%s sensitive %d", name, gtk_widget_get_sensitive(button));
    if (gtk_widget_get_sensitive(button)) g_signal_emit_by_name(button, "clicked");
}

/* The code of a cell drawn again */
static void draw_code(IpynbTab* t, guint index) {
    if (ipynb_doc_cell_type(t->doc, index) == IPYNB_CELL_CODE) ipynb_doc_set_source(t->doc, index, GTK_SIDE_SOME(CODES));
}

static void run(guint rounds) {
    ipynb_calls = g_string_new(NULL);
    events = g_string_new(NULL);
    refreshed = g_hash_table_new(NULL, NULL);
    side_dir = g_strdup_printf("%s/run%d", gtk_side_dir, gtk_side_me);
    config_dir = g_strdup_printf("%s/config%d", gtk_side_dir, gtk_side_me);
    for (guint round = 0; round < rounds; round++) {
        make_venv();
        write_mode("start", gtk_side_pick(3) != 0 ? "ok" : GTK_SIDE_SOME(STARTS));
        write_mode("list", GTK_SIDE_SOME(LISTS));
        gboolean no_resource = gtk_side_pick(12) == 0;
        if (no_resource) g_resources_unregister(jupyter_get_resource());
        IpynbTab* t = ipynb_side_tab(&win, (guint)gtk_side_pick(4));
        g_free(t->dir);
        t->dir = g_strdup(side_dir);
        for (gint k = 1 + gtk_side_pick(4); k > 0; k--) {
            guint at = (guint)gtk_side_pick((gint)ipynb_doc_n_cells(t->doc) + 1);
            ipynb_doc_insert_cell(t->doc, at, gtk_side_pick(5) == 0 ? IPYNB_CELL_MARKDOWN : IPYNB_CELL_CODE);
        }
        for (guint i = 0; i < ipynb_doc_n_cells(t->doc); i++) draw_code(t, i);
        ipynb_side_build_cells(t);
        /* The dialogs: the window's overlay over the tab */
        g_object_ref(t->root);
        gtk_window_set_child(GTK_WINDOW(win), NULL);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(t->root));
        g_object_unref(t->root);
        GtkWidget* bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
        gtk_box_prepend(GTK_BOX(t->root), bar);
        GtkWidget* kernel_button = CALL(ipynb_run_bar)(t, bar);
        gtk_box_append(GTK_BOX(bar), kernel_button);
        gtk_box_append(GTK_BOX(t->root), CALL(ipynb_run_input_row_new)(t));
        gtk_box_append(GTK_BOX(t->root), t->kernel_state);
        GtkWidget* popover = GTK_WIDGET(gtk_menu_button_get_popover(GTK_MENU_BUTTON(kernel_button)));
        gtk_side_watch_popover(popover);
        t->current = (guint)gtk_side_pick((gint)ipynb_doc_n_cells(t->doc) + 1);
        gtk_side_set_state(state_text, t);
        gtk_side_settle(win);
        GString* s = g_string_new(NULL);
        {
            gchar* dump = ipynb_side_dump(bar);
            g_string_append_printf(s, "bar\n%s", dump);
            g_free(dump);
            state(t, s);
            record("bar", s->str);
            g_string_truncate(s, 0);
        }
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(22);
            guint n = ipynb_doc_n_cells(t->doc);
            guint k = (guint)gtk_side_pick((gint)n + 1);
            g_string_append_printf(s, "step %d on %u: ", what, k);
            switch (what) {
            case 0:
            case 1:
            case 2:
                g_string_append(s, "run_cell");
                CALL(ipynb_run_cell)(t, k);
                break;
            case 3:
                if (n > 1 && gtk_side_pick(2)) {
                    t->anchor = ipynb_doc_cell_key(t->doc, (guint)gtk_side_pick((gint)n));
                    t->current = (guint)gtk_side_pick((gint)n);
                    k = t->current;
                }
                g_string_append_printf(s, "run_range %u", k);
                CALL(ipynb_run_range)(t, k);
                break;
            case 4:
                g_string_append(s, "run_from");
                CALL(ipynb_run_from)(t, k);
                break;
            case 5:
                t->current = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "run_advance from %u", t->current);
                CALL(ipynb_run_advance)(t);
                break;
            case 6: {
                GtkWidget* all = gtk_widget_get_first_child(bar);
                click(all, s, "Run All");
                break;
            }
            case 7:
                click(t->interrupt_button, s, "Interrupt");
                break;
            case 8:
                click(t->restart_button, s, "Restart");
                break;
            case 9: { /* a line typed */
                gboolean shown = gtk_widget_get_visible(t->input_row);
                gboolean password = gtk_widget_get_visible(t->input_password);
                g_string_append_printf(s, "input shown %d password %d", shown, password);
                if (!shown && gtk_side_pick(3) != 0) break;
                GtkWidget* e = password ? t->input_password : t->input_entry;
                gtk_editable_set_text(GTK_EDITABLE(e), "a line");
                g_signal_emit_by_name(e, "activate");
                break;
            }
            case 10:
            case 11:
                if (k < n) draw_code(t, k);
                g_string_append(s, "code drawn");
                break;
            case 12:
            case 13: { /* the kernel menu */
                g_string_append(s, "kernel menu");
                if (what == 13) { /* the kernels listed */
                    write_mode("list", "ok");
                    if (no_resource) g_resources_register(jupyter_get_resource());
                    no_resource = FALSE;
                }
                if (what == 12 && gtk_side_pick(3) == 0) write_mode("list", "empty");
                if (what == 13 && t->kernel == NULL) { /* a kernel on first */
                    CALL(ipynb_run_cell)(t, k);
                    gtk_side_settle_for(win, 400);
                }
                gtk_menu_button_popup(GTK_MENU_BUTTON(kernel_button));
                gtk_side_settle_for(win, 400);
                wait_list(t, win);
                gtk_side_settle_for(win, 400);
                gchar* dump = ipynb_side_dump(t->kernel_menu);
                gchar* m = masked(dump);
                g_string_append_printf(s, "\n%s", m);
                g_free(m);
                g_free(dump);
                GPtrArray* items = g_ptr_array_new();
                for (GtkWidget* c = gtk_widget_get_first_child(t->kernel_menu); c != NULL; c = gtk_widget_get_next_sibling(c)) {
                    if (GTK_IS_BUTTON(c)) g_ptr_array_add(items, c);
                }
                gint pick = gtk_side_pick((gint)items->len + 1);
                if (what == 12 && gtk_side_pick(2) == 0) { /* often the Python asked for */
                    for (guint j = 0; j < items->len; j++) {
                        GtkWidget* b = g_ptr_array_index(items, j);
                        if (g_object_get_data(G_OBJECT(b), "lookin-ipynb-kernel-spec") == NULL) pick = (gint)j;
                    }
                }
                if (what == 13) { /* often the kernel already chosen */
                    for (guint j = 0; j < items->len; j++) {
                        const IpynbKernelSpec* spec = g_object_get_data(g_ptr_array_index(items, j), "lookin-ipynb-kernel-spec");
                        if (spec != NULL && g_strcmp0(spec->name, ipynb_doc_kernel_name(t->doc)) == 0) pick = (gint)j;
                    }
                }
                if (pick < (gint)items->len) {
                    GtkWidget* item = g_ptr_array_index(items, pick);
                    g_string_append_printf(s, " item %d [%s]", pick, gtk_button_get_label(GTK_BUTTON(item)));
                    dialogs_left = 1 + gtk_side_pick(4);
                    guint id = g_timeout_add(5, drive, NULL);
                    g_signal_emit_by_name(item, "clicked");
                    GSource* left = g_main_context_find_source_by_id(NULL, id);
                    if (left != NULL) g_source_destroy(left);
                } else {
                    gtk_menu_button_popdown(GTK_MENU_BUTTON(kernel_button));
                }
                g_ptr_array_unref(items);
                break;
            }
            case 14:
                write_mode("start", GTK_SIDE_SOME(STARTS));
                write_mode("list", GTK_SIDE_SOME(LISTS));
                g_string_append(s, "modes");
                break;
            case 15:
                if (k < n) {
                    ipynb_doc_remove_cell(t->doc, k);
                    ipynb_side_build_cells(t);
                }
                g_string_append(s, "cell removed");
                break;
            case 16:
                if (gtk_side_pick(2) != 0) break;
                g_string_append(s, "run_stop");
                CALL(ipynb_run_stop)(t);
                break;
            case 17:
                no_resource = !no_resource;
                if (no_resource) {
                    g_resources_unregister(jupyter_get_resource());
                } else {
                    g_resources_register(jupyter_get_resource());
                }
                g_string_append_printf(s, "resource %d", !no_resource);
                break;
            default:
                g_string_append(s, "wait");
                gtk_side_wait(win, 150);
                break;
            }
            gtk_side_settle_for(win, 400);
            g_string_append_c(s, '\n');
            state(t, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_menu_button_popdown(GTK_MENU_BUTTON(kernel_button));
        CALL(ipynb_run_stop)(t);
        if (no_resource) g_resources_register(jupyter_get_resource());
        if (t->save_source != 0) g_source_remove(t->save_source);
        t->save_source = 0;
        gtk_side_wait(NULL, 10);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        g_free(t->kernel_python);
        g_free(t->kernel_env);
        g_free(t->kernel_error);
        g_free(t->kernel_details);
        ipynb_side_tab_free(t);
        g_hash_table_remove_all(refreshed);
        g_string_truncate(ipynb_calls, 0);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_run", run);
}
