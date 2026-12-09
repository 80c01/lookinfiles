/* Unit tests of ipynb_run (rust/lookin/src/jupyter/ipynb_run.rs): cells run
 * by a real kernel (ipynb_kernel.h) in a tab made by hand (ipynb_test_tab.h).
 * The kernel's bridge is a shell script written by the test as the Python
 * of the notebook folder's virtual environment (.venv/bin/python): each
 * cell's code says what it does (an output, an error, a line asked, running
 * until interrupted). Outputs and counts in the notebook, run states and
 * their marks, the kernel's label and buttons, the input row, the kernels
 * listed in the menu, a kernel that cannot start, run_stop.
 * Needs a display: skipped without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"
#include "jupyter/ipynb_kernel.h"

#include <glib/gstdio.h>

static const gchar BRIDGE[] =
    "#!/bin/sh\n"
    "emit() { printf '%s\\n' \"$1\"; }\n"
    "if [ \"$3\" = --list ]; then\n"
    "  emit '{\"ev\": \"kernels\", \"kernels\": [{\"name\": \"python3\", \"display_name\": \"Python 3\","
    " \"language\": \"python\"}, {\"name\": \"ir\", \"display_name\": \"R\", \"language\": \"R\"}]}'\n"
    "  exit 0\n"
    "fi\n"
    "n=0; asked=\n"
    "out() { emit \"{\\\"ev\\\": \\\"output\\\", \\\"id\\\": $1, \\\"json\\\": \\\"{\\\\\\\"name\\\\\\\": "
    "\\\\\\\"stdout\\\\\\\", \\\\\\\"output_type\\\\\\\": \\\\\\\"stream\\\\\\\", \\\\\\\"text\\\\\\\": "
    "\\\\\\\"$2\\\\\\\"}\\\"}\"; }\n"
    "done_() { emit \"{\\\"ev\\\": \\\"done\\\", \\\"id\\\": $1, \\\"status\\\": \\\"$2\\\"}\"; "
    "emit '{\"ev\": \"status\", \"state\": \"idle\"}'; }\n"
    "while IFS= read -r line; do\n"
    "  case $line in\n"
    "  *'\"op\": \"start\"'*)\n"
    "    emit '{\"ev\": \"status\", \"state\": \"starting\"}'\n"
    "    emit '{\"ev\": \"started\", \"kernelspec\": \"{\\\"display_name\\\": \\\"Python 3\\\", \\\"language\\\": "
    "\\\"python\\\", \\\"name\\\": \\\"python3\\\"}\", \"language_info\": \"{\\\"name\\\": \\\"python\\\"}\", "
    "\"display\": \"Python 3\", \"python\": \"/x/.venv/bin/python\", \"env\": \"x/.venv\"}'\n"
    "    emit '{\"ev\": \"status\", \"state\": \"idle\"}' ;;\n"
    "  *'\"op\": \"execute\"'*)\n"
    "    id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\": \\([0-9]*\\).*/\\1/p')\n"
    "    code=$(printf '%s' \"$line\" | sed -n 's/.*\"code\": \"\\([a-z]*\\).*/\\1/p')\n"
    "    n=$((n + 1))\n"
    "    emit '{\"ev\": \"status\", \"state\": \"busy\"}'\n"
    "    emit \"{\\\"ev\\\": \\\"execute_input\\\", \\\"id\\\": $id, \\\"count\\\": $n}\"\n"
    "    case $code in\n"
    "    err) out \"$id\" \"oops\"; done_ \"$id\" error ;;\n"
    "    ask) emit '{\"ev\": \"input_request\", \"prompt\": \"Name: \", \"password\": false}'; asked=$id ;;\n"
    "    slow) out \"$id\" \"working\"; asked=$id ;;\n"
    "    *) out \"$id\" \"out $n\"; done_ \"$id\" ok ;;\n"
    "    esac ;;\n"
    "  *'\"op\": \"input\"'*) out \"$asked\" \"got\"; done_ \"$asked\" ok; asked= ;;\n"
    "  *'\"op\": \"interrupt\"'*) [ -n \"$asked\" ] && done_ \"$asked\" error; asked= ;;\n"
    "  esac\n"
    "done\n";

static const gchar DOC[] =
    "{\"cells\": [{\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [],"
    " \"source\": \"hello\"}, {\"cell_type\": \"code\", \"execution_count\": 9, \"metadata\": {}, \"outputs\": [],"
    " \"source\": \"err\"}, {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": \"# T\"},"
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": \"ask\"}],"
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}";

static gchar* folder;

/* A folder with a virtual environment whose Python is the bridge above */
static void make_folder(void) {
    folder = g_dir_make_tmp("test-ipynb-run-XXXXXX", NULL);
    g_assert_nonnull(folder);
    gchar* lib = g_build_filename(folder, ".venv", "lib", "python3.12", "site-packages", "jupyter_client", NULL);
    g_assert_cmpint(g_mkdir_with_parents(lib, 0700), ==, 0);
    gchar* bin = g_build_filename(folder, ".venv", "bin", NULL);
    g_assert_cmpint(g_mkdir_with_parents(bin, 0700), ==, 0);
    gchar* cfg = g_build_filename(folder, ".venv", "pyvenv.cfg", NULL);
    g_assert_true(g_file_set_contents(cfg, "home = /usr/bin\n", -1, NULL));
    gchar* python = g_build_filename(bin, "python", NULL);
    g_assert_true(g_file_set_contents(python, BRIDGE, -1, NULL));
    g_assert_cmpint(g_chmod(python, 0755), ==, 0);
    g_free(python);
    g_free(cfg);
    g_free(bin);
    g_free(lib);
}

static void remove_folder(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    const gchar* name;
    while (d != NULL && (name = g_dir_read_name(d)) != NULL) {
        gchar* sub = g_build_filename(path, name, NULL);
        if (g_file_test(sub, G_FILE_TEST_IS_DIR) && !g_file_test(sub, G_FILE_TEST_IS_SYMLINK)) {
            remove_folder(sub);
        } else {
            g_remove(sub);
        }
        g_free(sub);
    }
    if (d != NULL) g_dir_close(d);
    g_rmdir(path);
}

static IpynbTab* setup(GtkWidget** win, GtkWidget** kernel_button) {
    g_setenv("LANGUAGE", "C", TRUE);
    make_folder();
    IpynbTab* t = ipynb_test_tab(DOC, win);
    g_free(t->dir);
    t->dir = g_strdup(folder);
    GtkWidget* bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
    gtk_box_prepend(GTK_BOX(t->root), bar);
    *kernel_button = ipynb_run_bar(t, bar);
    gtk_box_append(GTK_BOX(bar), *kernel_button);
    gtk_box_append(GTK_BOX(t->root), ipynb_run_input_row_new(t));
    gtk_box_append(GTK_BOX(t->root), t->kernel_state);
    gtk_box_append(GTK_BOX(t->root), t->info);
    ipynb_test_spin(20);
    return t;
}

static void teardown(IpynbTab* t, GtkWidget* win) {
    ipynb_run_stop(t);
    g_assert_null(t->kernel);
    g_assert_cmpuint(t->timing_source, ==, 0);
    g_assert_cmpuint(g_hash_table_size(t->running), ==, 0);
    if (t->save_source != 0) g_source_remove(t->save_source);
    t->save_source = 0;
    gtk_window_destroy(GTK_WINDOW(win));
    ipynb_test_spin(20);
    remove_folder(folder);
    g_clear_pointer(&folder, g_free);
}

/* Spin until no cell runs (at most 10 s) */
static void wait_idle(IpynbTab* t) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while ((g_hash_table_size(t->running) > 0 || t->kernel == NULL ||
            ipynb_kernel_get_state(t->kernel) != IPYNB_KERNEL_IDLE) &&
           g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, TRUE);
    }
    ipynb_test_spin(30);
}

static gboolean has(const gchar* text, const gchar* part) {
    return text != NULL && strstr(text, part) != NULL;
}

/* The state of the cell at index, its text checked to start with mark */
static IpynbRunState state_of(IpynbTab* t, guint index, const gchar* mark) {
    gchar* text = NULL;
    IpynbRunState s = ipynb_run_state(t, index, &text);
    if (mark == NULL) {
        g_assert_null(text);
    } else {
        g_assert_nonnull(text);
        g_assert_true(g_str_has_prefix(text, mark));
    }
    g_free(text);
    return s;
}

static void test_run(void) {
    if (no_display()) return;
    GtkWidget *win, *kernel_button;
    IpynbTab* t = setup(&win, &kernel_button);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->kernel_state)), ==, "No kernel");
    g_assert_false(gtk_widget_get_sensitive(t->restart_button)); /* nothing to restart */
    g_assert_false(gtk_widget_get_sensitive(t->interrupt_button));
    g_assert_cmpint(state_of(t, 0, NULL), ==, IPYNB_RUN_NONE);
    /* Run: waiting at once, then the output and the count */
    ipynb_run_cell(t, 0);
    g_assert_nonnull(t->kernel);
    g_assert_cmpint(state_of(t, 0, "waiting"), ==, IPYNB_RUN_WAITING);
    g_assert_true(t->dirty);
    wait_idle(t);
    g_assert_cmpint(state_of(t, 0, "✓"), ==, IPYNB_RUN_OK);
    gchar* json = ipynb_doc_to_json(t->doc);
    g_assert_true(has(json, "out 1"));
    g_assert_true(has(json, "\"execution_count\": 1"));
    g_free(json);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->kernel_state)), ==, "Kernel idle (x/.venv)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(t->kernel_state), ==, "/x/.venv/bin/python");
    g_assert_true(gtk_widget_get_sensitive(t->restart_button));
    g_assert_cmpstr(ipynb_doc_kernel(t->doc), ==, "Python 3");

    /* An error: its mark; the count of the cell given by the kernel */
    ipynb_run_cell(t, 1);
    wait_idle(t);
    g_assert_cmpint(state_of(t, 1, "✗"), ==, IPYNB_RUN_ERROR);
    g_assert_cmpint(ipynb_doc_cell_execution_count(t->doc, 1), ==, 2);
    /* A Markdown cell is not sent; out of range: nothing */
    ipynb_run_cell(t, 2);
    ipynb_run_cell(t, 9);
    g_assert_cmpuint(g_hash_table_size(t->running), ==, 0);
    g_assert_cmpint(state_of(t, 2, NULL), ==, IPYNB_RUN_NONE);

    /* A line asked: the input row, then Enter sends it */
    ipynb_run_cell(t, 3);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!gtk_widget_get_visible(t->input_row) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    g_assert_true(gtk_widget_get_visible(t->input_row));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->input_prompt)), ==, "Name: ");
    g_assert_true(gtk_widget_get_visible(t->input_entry));
    g_assert_false(gtk_widget_get_visible(t->input_password));
    g_assert_cmpint(state_of(t, 3, "●"), ==, IPYNB_RUN_RUNNING);
    gtk_editable_set_text(GTK_EDITABLE(t->input_entry), "me");
    g_signal_emit_by_name(t->input_entry, "activate");
    g_assert_false(gtk_widget_get_visible(t->input_row));
    wait_idle(t);
    g_assert_cmpint(state_of(t, 3, "✓"), ==, IPYNB_RUN_OK);
    json = ipynb_doc_to_json(t->doc);
    g_assert_true(has(json, "got"));
    g_free(json);
    teardown(t, win);
}

static void test_run_from(void) {
    if (no_display()) return;
    GtkWidget *win, *kernel_button;
    IpynbTab* t = setup(&win, &kernel_button);
    ipynb_doc_set_source(t->doc, 3, "fine");
    /* Run All: every code cell, in order */
    g_signal_emit_by_name(gtk_widget_get_first_child(gtk_widget_get_parent(kernel_button)), "clicked");
    wait_idle(t);
    g_assert_cmpint(ipynb_doc_cell_execution_count(t->doc, 0), ==, 1);
    g_assert_cmpint(ipynb_doc_cell_execution_count(t->doc, 1), ==, 2);
    g_assert_cmpint(ipynb_doc_cell_execution_count(t->doc, 3), ==, 3);
    /* From the second: its outputs cleared first, the first left */
    ipynb_run_from(t, 3);
    wait_idle(t);
    g_assert_cmpint(ipynb_doc_cell_execution_count(t->doc, 0), ==, 1);
    g_assert_cmpint(ipynb_doc_cell_execution_count(t->doc, 3), ==, 4);
    gchar* json = ipynb_doc_to_json(t->doc);
    g_assert_false(has(json, "out 3"));
    g_assert_true(has(json, "out 4"));
    g_free(json);
    /* A cell running until interrupted, run_stop while it runs */
    ipynb_doc_set_source(t->doc, 0, "slow");
    ipynb_run_cell(t, 0);
    ipynb_test_spin(300);
    g_assert_cmpuint(g_hash_table_size(t->running), ==, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->kernel_state)), ==, "Kernel busy (x/.venv)");
    g_assert_true(gtk_widget_get_sensitive(t->interrupt_button));
    g_signal_emit_by_name(t->interrupt_button, "clicked");
    wait_idle(t);
    g_assert_cmpint(state_of(t, 0, "✗"), ==, IPYNB_RUN_ERROR);
    ipynb_run_cell(t, 0);
    ipynb_test_spin(300);
    ipynb_run_stop(t);
    g_assert_null(t->kernel);
    g_assert_cmpuint(g_hash_table_size(t->running), ==, 0);
    g_assert_cmpint(state_of(t, 0, NULL), ==, IPYNB_RUN_NONE);
    teardown(t, win);
}

static void test_kernels(void) {
    if (no_display()) return;
    GtkWidget *win, *kernel_button;
    IpynbTab* t = setup(&win, &kernel_button);
    /* The menu lists the kernels, then the Python entry */
    gtk_menu_button_popup(GTK_MENU_BUTTON(kernel_button));
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (t->list_cancel == NULL && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    while (t->list_cancel != NULL && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    GString* items = g_string_new(NULL);
    for (GtkWidget* c = gtk_widget_get_first_child(t->kernel_menu); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c)) g_string_append_printf(items, "[%s]", gtk_button_get_label(GTK_BUTTON(c)));
    }
    g_assert_cmpstr(items->str, ==, "[Python 3][R][Python Interpreter…]");
    g_string_free(items, TRUE);
    /* R chosen: the notebook's kernel, started at once */
    GtkWidget* r = gtk_widget_get_next_sibling(gtk_widget_get_first_child(t->kernel_menu));
    g_signal_emit_by_name(r, "clicked");
    g_assert_cmpstr(ipynb_doc_kernel_name(t->doc), ==, "ir");
    g_assert_true(t->dirty);
    g_assert_nonnull(t->kernel);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->kernel_state)), ==, "Kernel starting…");
    g_assert_false(gtk_widget_get_visible(gtk_widget_get_ancestor(t->kernel_menu, GTK_TYPE_POPOVER)));
    /* The bridge says which kernel started */
    wait_idle(t);
    g_assert_cmpstr(ipynb_doc_kernel_name(t->doc), ==, "python3");
    ipynb_run_stop(t);

    /* No Python at all: the kernel cannot start, the label says why */
    gchar* venv = g_build_filename(folder, ".venv", NULL);
    gchar* away = g_build_filename(folder, "moved", NULL);
    g_assert_cmpint(g_rename(venv, away), ==, 0);
    gchar* path = g_strdup(g_getenv("PATH"));
    g_setenv("PATH", folder, TRUE);
    ipynb_run_cell(t, 0);
    g_setenv("PATH", path, TRUE);
    g_assert_null(t->kernel);
    g_assert_cmpuint(g_hash_table_size(t->running), ==, 0);
    g_assert_true(gtk_widget_has_css_class(t->kernel_state, "ipynb-error"));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->kernel_state)), ==, "Running cells needs Python 3");
    g_assert_false(gtk_widget_get_sensitive(t->restart_button));
    g_rename(away, venv);
    g_free(path);
    g_free(away);
    g_free(venv);
    teardown(t, win);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_run/run", test_run);
    g_test_add_func("/ipynb_run/run_from", test_run_from);
    g_test_add_func("/ipynb_run/kernels", test_kernels);
    return g_test_run();
}
