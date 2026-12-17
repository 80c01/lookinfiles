/* Differential test of remote_store (tools/rust_difftest.sh
 * src/explorer/remote_store.c), on the frame of gtk_side.h (each side its
 * own HOME, config, cache and runtime folders; g_random seeded the same
 * on both sides).
 *
 * Each round: a random ~/.ssh/config (Host lines with one or more names,
 * wildcards, HostName / User / Port / IdentityFile in any case, with "=" or
 * tabs, bad ports, comments, blank lines, a host repeated, a host without
 * lines) and a random remotes.xml (folders and machines with attributes
 * missing, empty, escaped, bad ports, a folder id repeated, a machine
 * without host, unknown elements, broken XML at times), then remote_init().
 * Random steps: a machine added (fields with markup characters) or
 * deleted, remote_find_by_id / remote_folder_find (known, unknown, NULL),
 * remote_folder_add (name and icon NULL, empty, known or not), removed,
 * counted, a machine put in a folder (or none), remote_machine_folder,
 * remote_machine_target, remote_machine_disk_local (remote paths "/",
 * "/home/u", "~", roots inside, outside, with trailing slashes, relative,
 * NULL; no mount point; most machines given a mount point after each
 * init, a few disks opened), remote_machine_mount_nth (0 to 4, NULL outputs),
 * the disk mounts cleared, ~/.ssh/config rewritten then
 * remote_reload_ssh_config() (machines connected or not), remote_save()
 * then the file read back, remote_free() then remote_init() (saved file
 * read again), the active machine, NULL apps and machines. Compared after
 * each step: the return values, every machine (all fields, its disk
 * mounts) and folder in order, remotes.xml, every message logged; the
 * sides' folders masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/remote_store.h"
#include "core/app_paths.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_remote_init(AppData* app);
void c_remote_free(AppData* app);
void c_remote_save(AppData* app);
void c_remote_machine_free(RemoteMachine* rm);
void c_remote_reload_ssh_config(AppData* app);
RemoteMachine* c_remote_find_by_id(AppData* app, const gchar* id);
GList* c_remote_machine_list(AppData* app);
GList* c_remote_folder_list(AppData* app);
void c_remote_machine_add(AppData* app, RemoteMachine* rm);
void c_remote_machine_delete(AppData* app, RemoteMachine* rm);
RemoteFolder* c_remote_folder_find(AppData* app, const gchar* id);
RemoteFolder* c_remote_machine_folder(AppData* app, const RemoteMachine* rm);
RemoteFolder* c_remote_folder_add(AppData* app, const gchar* name, const gchar* icon);
void c_remote_folder_remove(AppData* app, RemoteFolder* folder);
guint c_remote_folder_count(AppData* app, const RemoteFolder* folder);
void c_remote_machine_set_folder(RemoteMachine* rm, const RemoteFolder* folder);
SshTarget c_remote_machine_target(const RemoteMachine* rm);
gchar* c_remote_machine_disk_local(RemoteMachine* rm, const gchar* root);
void c_remote_machine_clear_disk_mounts(RemoteMachine* rm);
gboolean c_remote_machine_mount_nth(const RemoteMachine* rm, guint i, const gchar** local, const gchar** root);
RemoteMachine* c_remote_get_active_machine(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const HOSTS[] = {"alpha", "beta", "gamma.example.org", "10.0.0.7", "web-*", "db?", "alpha"};
static const gchar* const KEYS[] = {"HostName", "hostname", "User", "USER", "Port", "port", "IdentityFile",
                                    "identityfile", "ForwardAgent", "Hostname"};
static const gchar* const VALUES[] = {"srv", "user1", "22", "2222", "0", "-4", "abc", "~/.ssh/id_rsa", "a b", "yes", "beta"};
static const gchar* const PORTS[] = {"0", "-4", "2222", "x", "-1"};
static const gchar* const SEPS[] = {" ", "\t", "=", " = ", "  "};
static const gchar* const TEXTS[] = {"", "plain", "a&b", "<x>", "q\"uote", "it's", "~/dir", "/srv/data", "é ü"};
static const gchar* const ICONS[] = {"folder", "nf-fa-server", "unknown-icon", "", "nf-md-database"};
static const gchar* const ROOTS[] = {"/", "//", "/home/u", "/home/u/", "/home/u/src", "/home/uu", "/home/uu/", "/mnt/d",
                                     "/mnt/d/", "/mnt//d", "rel/x", "", "~/x", "/home/u//a/", "/home/u//", "/x//"};
static const gchar* const PATHS[] = {"/", "/home/u", "/home/u/", "~", "", "/mnt"};

static gchar* side_masked(const gchar* text) {
    static GRegex* side;
    if (side == NULL) side = g_regex_new("side[01]", 0, 0, NULL);
    if (text == NULL) return g_strdup("(null)");
    return g_regex_replace_literal(side, text, -1, 0, "<side>", 0, NULL);
}

static const gchar* s(const gchar* v) {
    return v != NULL ? v : "(null)";
}

static void write_ssh_config(void) {
    GString* t = g_string_new(NULL);
    gint lines = gtk_side_pick(24);
    for (gint i = 0; i < lines; i++) {
        gint k = gtk_side_pick(10);
        if (k == 0) g_string_append(t, "# comment Host x\n");
        else if (k == 1) g_string_append(t, gtk_side_pick(2) ? "\n" : "   \t\n");
        else if (k <= 4) {
            g_string_append_printf(t, "%s%s%s%s", gtk_side_pick(4) == 0 ? "  " : "", gtk_side_pick(3) == 0 ? "host" : "Host",
                                   GTK_SIDE_SOME(SEPS), GTK_SIDE_SOME(HOSTS));
            if (gtk_side_pick(4) == 0) g_string_append_printf(t, " %s", GTK_SIDE_SOME(HOSTS));
            g_string_append_c(t, '\n');
        } else if (k == 5) {
            g_string_append_printf(t, gtk_side_pick(2) ? "%s\n" : "  Port %s\n",
                                   gtk_side_pick(2) ? GTK_SIDE_SOME(KEYS) : GTK_SIDE_SOME(PORTS));
        } else {
            g_string_append_printf(t, "%s%s%s%s\n", gtk_side_pick(2) ? "    " : "", GTK_SIDE_SOME(KEYS), GTK_SIDE_SOME(SEPS),
                                   GTK_SIDE_SOME(VALUES));
        }
    }
    gchar* dir = g_build_filename(g_get_home_dir(), ".ssh", NULL);
    g_mkdir_with_parents(dir, 0700);
    gchar* path = g_build_filename(dir, "config", NULL);
    if (gtk_side_pick(8) == 0) g_remove(path);
    else g_file_set_contents(path, t->str, -1, NULL);
    g_free(path);
    g_free(dir);
    g_string_free(t, TRUE);
}

static gchar* xml_path(void) {
    gchar* dir = app_config_dir();
    g_mkdir_with_parents(dir, 0700);
    gchar* path = g_build_filename(dir, "remotes.xml", NULL);
    g_free(dir);
    return path;
}

static void attr(GString* t, const gchar* name, const gchar* value) {
    if (gtk_side_pick(5) == 0) return; /* missing */
    gchar* v = g_markup_escape_text(value, -1);
    g_string_append_printf(t, " %s=\"%s\"", name, v);
    g_free(v);
}

static void write_remotes_xml(void) {
    gchar* path = xml_path();
    if (gtk_side_pick(6) == 0) {
        g_remove(path);
        g_free(path);
        return;
    }
    GString* t = g_string_new("<?xml version=\"1.0\"?>\n<remotes>\n");
    gint n = gtk_side_pick(8);
    for (gint i = 0; i < n; i++) {
        gint k = gtk_side_pick(6);
        if (k < 2) {
            g_string_append(t, "  <folder");
            gchar* id = g_strdup_printf("rfold_%d", gtk_side_pick(3));
            attr(t, "id", gtk_side_pick(6) == 0 ? "" : id);
            attr(t, "name", GTK_SIDE_SOME(TEXTS));
            attr(t, "icon", GTK_SIDE_SOME(ICONS));
            attr(t, "expanded", gtk_side_pick(2) ? "false" : gtk_side_pick(2) ? "true" : "no");
            g_free(id);
            g_string_append(t, "/>\n");
        } else if (k == 5) {
            g_string_append(t, "  <other id=\"x\" host=\"h\"/>\n");
        } else {
            g_string_append(t, "  <machine");
            gchar* id = g_strdup_printf("rem_%d", gtk_side_pick(4));
            attr(t, "id", id);
            attr(t, "name", GTK_SIDE_SOME(TEXTS));
            attr(t, "host", gtk_side_pick(6) == 0 ? "" : GTK_SIDE_SOME(HOSTS));
            attr(t, "user", GTK_SIDE_SOME(TEXTS));
            attr(t, "port", GTK_SIDE_SOME(VALUES));
            attr(t, "path", GTK_SIDE_SOME(PATHS));
            attr(t, "key", GTK_SIDE_SOME(TEXTS));
            gchar* folder = g_strdup_printf("rfold_%d", gtk_side_pick(4));
            attr(t, "folder", gtk_side_pick(4) == 0 ? "" : folder);
            g_free(folder);
            g_free(id);
            g_string_append(t, "/>\n");
        }
    }
    if (gtk_side_pick(10) == 0) g_string_append(t, "<machine host=\"broken\"");
    else g_string_append(t, "</remotes>\n");
    g_file_set_contents(path, t->str, -1, NULL);
    g_string_free(t, TRUE);
    g_free(path);
}

static gint index_of(GList* list, gpointer item) {
    return item == NULL ? -2 : g_list_index(list, item);
}

static gchar* state_of(AppData* app) {
    GString* t = g_string_new(NULL);
    GList* machines = CALL(remote_machine_list)(app);
    for (GList* l = machines; l != NULL; l = l->next) {
        RemoteMachine* rm = l->data;
        g_string_append_printf(t, "machine %s name '%s' host '%s' user '%s' port %d path '%s' key '%s' mount %s "
                               "connected %d ssh %d folder %s disks",
                               s(rm->id), s(rm->name), s(rm->host), s(rm->user), rm->port, s(rm->remote_path),
                               s(rm->identity_file), s(rm->mount_point), rm->is_connected, rm->from_ssh_config,
                               s(rm->folder_id));
        for (guint i = 0; rm->disk_mounts != NULL && i < rm->disk_mounts->len; i++) {
            RemoteDiskMount* d = g_ptr_array_index(rm->disk_mounts, i);
            g_string_append_printf(t, " [%s <- %s exists %d]", s(d->local), s(d->root),
                                   d->local != NULL && g_file_test(d->local, G_FILE_TEST_IS_DIR));
        }
        g_string_append_c(t, '\n');
    }
    for (GList* l = CALL(remote_folder_list)(app); l != NULL; l = l->next) {
        RemoteFolder* f = l->data;
        g_string_append_printf(t, "folder %s name '%s' icon %s expanded %d\n", s(f->id), s(f->name), s(f->icon),
                               f->expanded);
    }
    g_string_append_printf(t, "current %s", s(app->current_remote_id));
    gchar* m = side_masked(t->str);
    g_string_free(t, TRUE);
    return m;
}

/* Most machines get a mount point, some remote paths changed (as a
 * connection does), a few disks opened */
static void give_mounts(AppData* app) {
    for (GList* l = CALL(remote_machine_list)(app); l != NULL; l = l->next) {
        RemoteMachine* rm = l->data;
        if (gtk_side_pick(4) == 0) continue;
        rm->mount_point = g_strdup_printf("%s/mnt/%s", gtk_side_dir, rm->id);
        if (gtk_side_pick(2)) {
            g_free(rm->remote_path);
            rm->remote_path = g_strdup(GTK_SIDE_SOME(PATHS));
        }
        for (gint k = gtk_side_pick(3); k > 0; k--) g_free(CALL(remote_machine_disk_local)(rm, GTK_SIDE_SOME(ROOTS)));
    }
}

static RemoteMachine* some_machine(AppData* app) {
    GList* list = CALL(remote_machine_list)(app);
    guint n = g_list_length(list);
    if (n == 0 || gtk_side_pick(10) == 0) return NULL;
    return g_list_nth_data(list, gtk_side_pick((gint)n));
}

static RemoteFolder* some_folder(AppData* app) {
    GList* list = CALL(remote_folder_list)(app);
    guint n = g_list_length(list);
    if (n == 0 || gtk_side_pick(6) == 0) return NULL;
    return g_list_nth_data(list, gtk_side_pick((gint)n));
}

static RemoteMachine* new_machine(void) {
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->id = g_strdup_printf("%s%d", gtk_side_pick(4) == 0 ? "r<&>" : "added_", gtk_side_pick(5));
    rm->name = g_strdup(GTK_SIDE_SOME(TEXTS));
    rm->host = gtk_side_pick(8) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(HOSTS));
    rm->user = gtk_side_pick(6) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(TEXTS));
    rm->port = gtk_side_pick(3000) - 2;
    rm->remote_path = gtk_side_pick(6) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(PATHS));
    rm->identity_file = gtk_side_pick(6) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(TEXTS));
    rm->from_ssh_config = gtk_side_pick(4) == 0;
    rm->folder_id = gtk_side_pick(2) ? NULL : g_strdup_printf("rfold_%d", gtk_side_pick(3));
    if (gtk_side_pick(2)) rm->mount_point = g_build_filename(gtk_side_dir, "mnt", NULL);
    return rm;
}

static gchar* xml_text(void) {
    gchar* path = xml_path();
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("(none)");
    g_free(path);
    return text;
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        g_random_set_seed((guint32)gtk_side_pick(1 << 30));
        write_ssh_config();
        write_remotes_xml();
        AppData* app = g_new0(AppData, 1);
        app->current_remote_id = g_strdup("stale"); /* remote_init() drops it (not freed in C) */
        gchar* stale = app->current_remote_id;
        CALL(remote_init)(app);
        g_free(stale);
        give_mounts(app);
        gchar* st = state_of(app);
        gchar* label = g_strdup_printf("round %u init", round);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 5 + gtk_side_pick(30);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(28);
            if (what >= 22) what = what >= 25 ? 12 : 10; /* disks more often */
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "step %d: ", what);
            RemoteMachine* rm = some_machine(app);
            RemoteFolder* folder = some_folder(app);
            GList* ml = CALL(remote_machine_list)(app);
            GList* fl = CALL(remote_folder_list)(app);
            g_string_append_printf(r, "machine %d folder %d: ", index_of(ml, rm), index_of(fl, folder));
            switch (what) {
            case 0: {
                RemoteMachine* m = new_machine();
                CALL(remote_machine_add)(app, m);
                g_string_append(r, "add");
                break;
            }
            case 1:
                if (rm != NULL) {
                    CALL(remote_machine_delete)(app, rm);
                    g_string_append(r, "delete");
                }
                break;
            case 2: {
                const gchar* id = rm != NULL ? rm->id : gtk_side_pick(2) ? "nope" : NULL;
                gchar* idc = g_strdup(id);
                RemoteMachine* f = CALL(remote_find_by_id)(gtk_side_pick(10) == 0 ? NULL : app, idc);
                g_string_append_printf(r, "find %s: %d", s(idc), index_of(CALL(remote_machine_list)(app), f));
                g_free(idc);
                break;
            }
            case 3: {
                const gchar* id = folder != NULL ? folder->id : gtk_side_pick(2) ? "rfold_9" : NULL;
                gchar* idc = g_strdup(id);
                RemoteFolder* f = CALL(remote_folder_find)(gtk_side_pick(10) == 0 ? NULL : app, idc);
                g_string_append_printf(r, "folder find %s: %d", s(idc), index_of(CALL(remote_folder_list)(app), f));
                g_free(idc);
                break;
            }
            case 4: {
                const gchar* name = gtk_side_pick(4) == 0 ? NULL : GTK_SIDE_SOME(TEXTS);
                const gchar* icon = gtk_side_pick(4) == 0 ? NULL : GTK_SIDE_SOME(ICONS);
                RemoteFolder* f = CALL(remote_folder_add)(gtk_side_pick(12) == 0 ? NULL : app, name, icon);
                g_string_append_printf(r, "folder add %s %s: %d", s(name), s(icon), index_of(CALL(remote_folder_list)(app), f));
                break;
            }
            case 5:
                CALL(remote_folder_remove)(gtk_side_pick(12) == 0 ? NULL : app, folder);
                g_string_append(r, "folder remove");
                break;
            case 6:
                g_string_append_printf(r, "count %u",
                                       CALL(remote_folder_count)(gtk_side_pick(12) == 0 ? NULL : app, folder));
                break;
            case 7:
                CALL(remote_machine_set_folder)(rm, folder);
                g_string_append(r, "set folder");
                break;
            case 8:
                g_string_append_printf(r, "machine folder %d",
                                       index_of(CALL(remote_folder_list)(app), CALL(remote_machine_folder)(app, rm)));
                break;
            case 9:
                if (rm != NULL) {
                    SshTarget t = CALL(remote_machine_target)(rm);
                    g_string_append_printf(r, "target %d %d %d %d", t.host == rm->host, t.user == rm->user,
                                           t.port == rm->port, t.identity_file == rm->identity_file);
                }
                break;
            case 10:
            case 11: {
                if (rm != NULL && gtk_side_pick(3) == 0) {
                    g_free(rm->remote_path);
                    rm->remote_path = gtk_side_pick(6) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(PATHS));
                }
                if (rm != NULL && (rm->mount_point == NULL ? gtk_side_pick(4) != 0 : gtk_side_pick(8) == 0)) {
                    g_free(rm->mount_point);
                    rm->mount_point = gtk_side_pick(4) == 0 ? NULL : g_build_filename(gtk_side_dir, "mnt", NULL);
                }
                const gchar* root = gtk_side_pick(10) == 0 ? NULL : GTK_SIDE_SOME(ROOTS);
                if (rm != NULL && gtk_side_pick(6) == 0) { /* the whole machine mounted, its root asked */
                    g_free(rm->remote_path);
                    rm->remote_path = g_strdup("/");
                    root = gtk_side_pick(2) ? "/" : "//";
                }
                gchar* local = CALL(remote_machine_disk_local)(rm, root);
                gchar* lm = side_masked(local);
                gchar* dm = side_masked(gtk_side_dir);
                g_string_append_printf(r, "disk local %s: %s (dir %s)", s(root), lm, dm);
                g_free(dm);
                g_free(lm);
                g_free(local);
                break;
            }
            case 12: {
                guint len = rm != NULL && rm->disk_mounts != NULL ? rm->disk_mounts->len : 0;
                guint n = (guint)gtk_side_pick((gint)len + 3); /* up to past the last one */
                const gchar* local = "unset";
                const gchar* root = "unset";
                gboolean outs = gtk_side_pick(4) != 0;
                gboolean ok = CALL(remote_machine_mount_nth)(rm, n, outs ? &local : NULL, outs ? &root : NULL);
                gchar* lm = side_masked(local);
                g_string_append_printf(r, "mount %u: %d %s %s", n, ok, lm, s(root));
                g_free(lm);
                break;
            }
            case 13:
                CALL(remote_machine_clear_disk_mounts)(rm);
                g_string_append(r, "clear disks");
                break;
            case 14:
                for (GList* l = CALL(remote_machine_list)(app); l != NULL; l = l->next) {
                    if (gtk_side_pick(3) == 0) ((RemoteMachine*)l->data)->is_connected ^= TRUE;
                }
                write_ssh_config();
                CALL(remote_reload_ssh_config)(gtk_side_pick(12) == 0 ? NULL : app);
                g_string_append(r, "reload ssh");
                break;
            case 15:
            case 16: {
                CALL(remote_save)(gtk_side_pick(12) == 0 ? NULL : app);
                gchar* x = xml_text();
                g_string_append_printf(r, "save:\n%s", x);
                g_free(x);
                break;
            }
            case 17:
                if (gtk_side_pick(3) == 0) CALL(remote_save)(app);
                if (gtk_side_pick(3) == 0) write_ssh_config();
                CALL(remote_free)(app);
                g_string_append_printf(r, "free: %s %d\n", s(app->current_remote_id), app->remote_store != NULL);
                CALL(remote_init)(app);
                give_mounts(app);
                g_string_append(r, "init again");
                break;
            case 18: {
                g_free(app->current_remote_id);
                app->current_remote_id = rm != NULL ? g_strdup(rm->id) : gtk_side_pick(2) ? g_strdup("nope") : NULL;
                RemoteMachine* a = CALL(remote_get_active_machine)(gtk_side_pick(10) == 0 ? NULL : app);
                g_string_append_printf(r, "active %d", index_of(CALL(remote_machine_list)(app), a));
                break;
            }
            case 19: {
                RemoteMachine* m = gtk_side_pick(4) == 0 ? NULL : new_machine();
                if (m != NULL && gtk_side_pick(2)) {
                    m->mount_point = g_build_filename(gtk_side_dir, "mnt", NULL);
                    gchar* l = CALL(remote_machine_disk_local)(m, "/srv/x");
                    gchar* lm = side_masked(l);
                    g_string_append_printf(r, "disk %s exists %d ", lm, l != NULL && g_file_test(l, G_FILE_TEST_IS_DIR));
                    CALL(remote_machine_free)(m);
                    g_string_append_printf(r, "after free exists %d ", l != NULL && g_file_test(l, G_FILE_TEST_IS_DIR));
                    g_free(lm);
                    g_free(l);
                } else {
                    CALL(remote_machine_free)(m);
                }
                g_string_append(r, "machine free");
                break;
            }
            case 20:
                g_string_append_printf(r, "lists of NULL %d %d", CALL(remote_machine_list)(NULL) != NULL,
                                       CALL(remote_folder_list)(NULL) != NULL);
                CALL(remote_init)(NULL);
                CALL(remote_free)(NULL);
                CALL(remote_reload_ssh_config)(NULL);
                CALL(remote_machine_set_folder)(NULL, folder);
                break;
            default:
                if (folder != NULL) folder->expanded ^= TRUE;
                g_string_append(r, "toggle folder");
                break;
            }
            g_string_append_c(r, '\n');
            st = state_of(app);
            g_string_append(r, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, r->str);
            g_free(label);
            g_string_free(r, TRUE);
        }
        CALL(remote_free)(app);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    /* Each side its own HOME (~/.ssh/config), configuration and mount
     * folders (both sides run at once), set before GLib reads them */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR"};
    for (guint i = 0; side != NULL && i < G_N_ELEMENTS(VARS); i++) {
        const gchar* dir = g_getenv(VARS[i]) != NULL ? g_getenv(VARS[i]) : g_getenv("HOME");
        gchar* own = g_strdup_printf("%s/%s-side%s", dir, VARS[i], side);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "remote_store", run);
}
