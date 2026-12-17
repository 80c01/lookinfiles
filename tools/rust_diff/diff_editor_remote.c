/* Differential test of editor_remote (tools/rust_difftest.sh
 * src/editor/editor_remote.c), on the frame of gtk_side.h.
 *
 * Each side mounts a folder of its own as /virtual/r: the "ssh" run is
 * this program again, serving SFTP on its standard input and output
 * (tests/sftp_test_server.h), its master socket a plain file (as
 * diff_vfs_watch.c); /virtual/dead is a machine without a master
 * connection. Each round writes files there (empty, text, invalid UTF-8
 * with NULs, exactly the 2 MiB editing cap, one byte more, a folder) and
 * the same ones in a local folder. Random steps: editor_remote_get_contents()
 * of a remote, local, missing or dead path (len NULL at times, error NULL
 * at times); editor_remote_open() of a remote, missing or dead path, at
 * times with an editor tab of that path already in app->editors, then
 * the main loop run until the read is done. editor_open_contents() and
 * editor_open_text_file() are fakes (wrapped, still C) recording their
 * calls (the contents: length, checksum, NUL ending). Compared after each
 * step: the return values, the contents (length and checksum), the error
 * (domain, code, message with the side's folder masked), the calls of the
 * fakes, the text of app->buffer; every message logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_open_contents -Wl,--wrap=editor_open_text_file"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_remote.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "editor/editor_private.h"
#include "gtk_side.h"

#include "../../tests/sftp_test_server.h"

gboolean c_editor_remote_get_contents(const gchar* path, gchar** contents, gsize* len, GError** error);
void c_editor_remote_open(AppData* app, const gchar* name, const gchar* full);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* program;
static gchar* root;  /* the mounted folder */
static gchar* local; /* the same files, local */
static gint done;

static gchar* mask(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, root, -1);
    gchar* a = g_strjoinv("<root>", parts);
    g_strfreev(parts);
    parts = g_strsplit(a, local, -1);
    gchar* b = g_strjoinv("<local>", parts);
    g_strfreev(parts);
    g_free(a);
    return b;
}

static void describe(GString* s, const gchar* data, gsize len) {
    guint32 sum = 0;
    for (gsize i = 0; i < len; i++) sum = sum * 31 + (guchar)data[i];
    g_string_append_printf(s, "len %" G_GSIZE_FORMAT " sum %u nul %d", len, sum, data[len] == '\0');
}

void __wrap_editor_open_contents(AppData* app, const gchar* name, const gchar* full, gchar* contents, gsize len);
void __wrap_editor_open_contents(AppData* app, const gchar* name, const gchar* full, gchar* contents, gsize len) {
    (void)app;
    g_string_append_printf(events, "[open contents %s %s ", name, full);
    describe(events, contents, len);
    g_string_append(events, "]");
    g_free(contents);
    done++;
}

void __wrap_editor_open_text_file(AppData* app, const gchar* name, const gchar* full);
void __wrap_editor_open_text_file(AppData* app, const gchar* name, const gchar* full) {
    (void)app;
    g_string_append_printf(events, "[open text file %s %s]", name, full);
    done++;
}

static void on_buffer_changed(GtkTextBuffer* b, gpointer data) {
    (void)b;
    (void)data;
    done++;
}

static void write_files(void) {
    gsize cap = 2 * 1024 * 1024;
    for (gint side = 0; side < 2; side++) {
        const gchar* dir = side == 0 ? root : local;
        gchar* p;
        p = g_build_filename(dir, "empty.txt", NULL);
        g_file_set_contents(p, "", 0, NULL);
        g_free(p);
        gint n = gtk_side_pick(200);
        gchar* text = g_strnfill(n, 'a' + gtk_side_pick(26));
        p = g_build_filename(dir, "text.txt", NULL);
        g_file_set_contents(p, text, n, NULL);
        g_free(p);
        g_free(text);
        p = g_build_filename(dir, "bin.dat", NULL);
        g_file_set_contents(p, "a\0b\xff\xfe\0", 6, NULL);
        g_free(p);
        gchar* big = g_malloc(cap + 1);
        memset(big, 'x', cap + 1);
        big[gtk_side_pick(1000)] = '\n';
        p = g_build_filename(dir, "cap.txt", NULL);
        g_file_set_contents(p, big, cap, NULL);
        g_free(p);
        p = g_build_filename(dir, "over.txt", NULL);
        g_file_set_contents(p, big, cap + 1, NULL);
        g_free(p);
        g_free(big);
        p = g_build_filename(dir, "folder", NULL);
        g_mkdir_with_parents(p, 0755);
        g_free(p);
    }
}

static const gchar* const NAMES[] = {"empty.txt", "text.txt", "bin.dat", "cap.txt", "over.txt", "folder", "missing.txt"};

/* A path of the step: remote (0), local (1), dead machine (2) */
static gchar* path_of(gint kind, const gchar* name) {
    if (kind == 0) return g_strdup_printf("/virtual/r/%s", name);
    if (kind == 1) return g_build_filename(local, name, NULL);
    return g_strdup_printf("/virtual/dead/%s", name);
}

static void wait_done(gint want) {
    gint64 until = g_get_monotonic_time() + 20 * G_USEC_PER_SEC;
    while (done < want && g_get_monotonic_time() < until) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(500);
    }
    if (done < want) g_string_append(events, "[not done]");
    while (g_main_context_iteration(NULL, FALSE)) {
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    gchar* side_dir = g_strdup_printf("%s/dir%d", gtk_side_dir, gtk_side_me);
    root = g_build_filename(side_dir, "remote", NULL);
    local = g_build_filename(side_dir, "local", NULL);
    gchar* runtime = g_build_filename(side_dir, "run", NULL);
    g_mkdir_with_parents(root, 0700);
    g_mkdir_with_parents(local, 0700);
    g_mkdir_with_parents(runtime, 0700);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    ssh_session_set_program(program);
    SshTarget host = {.host = "editor-remote-host"};
    gchar* sock = ssh_session_control_path(&host);
    if (sock == NULL || !g_file_set_contents(sock, "", 0, NULL)) g_error("no master socket");
    vfs_mount("/virtual/r", &host, root);
    SshTarget dead = {.host = "dead-host"};
    vfs_mount("/virtual/dead", &dead, "/srv");
    for (guint round = 0; round < rounds; round++) {
        write_files();
        AppData* app = g_new0(AppData, 1);
        app->buffer = gtk_text_buffer_new(NULL);
        g_signal_connect(app->buffer, "changed", G_CALLBACK(on_buffer_changed), NULL);
        EditorTab* other = g_new0(EditorTab, 1);
        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(2);
            gint kind = gtk_side_pick(4) == 0 ? 2 : gtk_side_pick(3) == 0 && what == 0 ? 1 : 0;
            const gchar* name = GTK_SIDE_SOME(NAMES);
            gchar* path = path_of(kind, name);
            gchar* shown = mask(path);
            g_string_append_printf(s, "step %d kind %d %s: ", what, kind, shown);
            g_free(shown);
            if (what == 0) {
                gboolean want_len = gtk_side_pick(4) > 0, want_error = gtk_side_pick(4) > 0;
                gchar* contents = NULL;
                gsize len = 777;
                GError* error = NULL;
                gboolean ok = CALL(editor_remote_get_contents)(path, &contents, want_len ? &len : NULL,
                                                               want_error ? &error : NULL);
                g_string_append_printf(s, "get %d ", ok);
                if (ok) {
                    describe(s, contents, want_len ? len : strlen(contents));
                    if (want_len) g_string_append_printf(s, " len out %" G_GSIZE_FORMAT, len);
                } else {
                    g_string_append_printf(s, "contents %s len %" G_GSIZE_FORMAT, contents ? "set" : "NULL", len);
                }
                if (error != NULL) {
                    gchar* m = mask(error->message);
                    g_string_append_printf(s, " error %s %d %s", g_quark_to_string(error->domain), error->code, m);
                    g_free(m);
                    g_error_free(error);
                }
                g_free(contents);
            } else {
                gboolean opened = gtk_side_pick(4) == 0;
                if (opened) {
                    g_free(other->path);
                    other->path = g_strdup(path);
                    app->editors = g_list_prepend(app->editors, other);
                }
                gtk_text_buffer_set_text(app->buffer, "before", -1);
                done = 0;
                CALL(editor_remote_open)(app, name, path);
                wait_done(1);
                g_string_append_printf(s, "open (tab open %d)", opened);
                if (opened) app->editors = g_list_remove(app->editors, other);
            }
            GtkTextIter a, b;
            gtk_text_buffer_get_bounds(app->buffer, &a, &b);
            gchar* text = gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
            g_string_append_printf(s, "\n%s\nbuffer %s", events->str, text);
            g_free(text);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
            g_free(path);
        }
        g_object_unref(app->buffer);
        g_list_free(app->editors);
        g_free(other->path);
        g_free(other);
        g_free(app);
    }
    vfs_unmount("/virtual/dead");
    vfs_unmount("/virtual/r");
    g_free(sock);
    g_free(runtime);
    g_free(side_dir);
}

/* Called as ssh: "... -s <destination> sftp" */
static gboolean is_ssh_call(int argc, char** argv) {
    return argc >= 3 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0;
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        Server srv = {.fd = 0, .out_fd = 1};
        server_main(&srv);
        return 0;
    }
    program = g_canonicalize_filename(argv[0], NULL);
    return gtk_side_main(argc, argv, "editor_remote", run);
}
