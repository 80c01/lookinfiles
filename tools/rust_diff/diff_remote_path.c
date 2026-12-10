/* Differential test of remote_path (tools/rust_difftest.sh
 * src/core/remote_path.c), on the frame of gtk_side.h. The machines
 * (remote_store) and vfs are Rust on both sides.
 *
 * Each round: an AppData with random machines (names empty or not, a host
 * "" or NULL, at times one without name nor host mounted above the others,
 * connected or not, mount points that share prefixes, with trailing
 * slashes or none, remote paths NULL, "", "~", "~/", "/", "/srv", "/srv/",
 * disks opened at roots inside or outside them) and a current
 * machine (or none). Random steps: remote_path_map_to_display() and
 * remote_path_map_from_display() on random paths, mounts, names and roots
 * (NULL and empty ones too; texts with blanks, "..", "~", other names;
 * a NULL out_local); remote_path_display(), _display_name(),
 * _display_parent(), _parse() (out_local NULL or not), _locate() (each
 * output NULL or not), _active(), _refuse() on paths of the machines, of
 * a vfs mount, local, NULL; the folders of every machine and disk (with
 * a '/' after or not) named, their parents and maps, their roots read
 * back. Compared after each step: the return values, the outputs (the
 * targets as which machine's strings they are), the notice; every message
 * logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "core/remote_path.h"
#include "core/app_events.h"
#include "core/vfs.h"
#include "explorer/remote_store.h"
#include "gtk_side.h"

gchar* c_remote_path_map_to_display(const gchar* path, const gchar* mount, const gchar* name, const gchar* root);
gboolean c_remote_path_map_from_display(const gchar* text, const gchar* mount, const gchar* name, const gchar* root,
                                        gchar** out_local);
gchar* c_remote_path_display(AppData* app, const gchar* path);
gboolean c_remote_path_refuse(AppData* app, const gchar* path, const gchar* message);
gchar* c_remote_path_display_name(AppData* app, const gchar* path);
gchar* c_remote_path_display_parent(AppData* app, const gchar* path);
gboolean c_remote_path_parse(AppData* app, const gchar* text, gchar** out_local);
gboolean c_remote_path_locate(AppData* app, const gchar* path, SshTarget* target, gchar** remote, gchar** machine);
gboolean c_remote_path_active(AppData* app, SshTarget* target, gchar** machine);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const MOUNTS[] = {"/m/a", "/m/a/", "/m/ab", "/m/b", "/m", "/", "/v"};
static const gchar* const ROOTS[] = {"~", "", "~/", "/", "/srv", "/srv/", "/srv/data", "/srv//"};
static const gchar* const NAMES[] = {"srv", "db", "", "sr", "srv2", "a:b"};
static const gchar* const TAILS[] = {"", "/", "/x", "/x/y.txt", "//x", "/x/", "/..", "2", "b/x", "/x/../.."};
static const gchar* const TEXTS[] = {"", "~", "~/", "~/p/a.txt", "p", "/", "/srv", "/srv/data", "/srv/database", "/srv/data/x",
                                     "/etc/hosts", "~/a/../b", "~/../o", "..", "/srv/../etc", "x/./y", "/srvx/a", "/srv/datab/c",
                                     "~x/y"};

static const gchar* some(const gchar* const* list, gint n, gint null_one_in) {
    if (null_one_in > 0 && gtk_side_pick(null_one_in) == 0) return NULL;
    return gtk_side_some(list, n);
}
#define SOME(list, k) some(list, G_N_ELEMENTS(list), k)

static const gchar* s(const gchar* v) {
    return v != NULL ? v : "(null)";
}

/* A path at or near a mount, or elsewhere */
static gchar* some_path(void) {
    if (gtk_side_pick(10) == 0) return NULL;
    if (gtk_side_pick(8) == 0) return g_strdup("/home/me/a.txt");
    const gchar* m = GTK_SIDE_SOME(MOUNTS);
    gchar* base = g_strdup(m);
    if (gtk_side_pick(3) == 0 && g_str_has_suffix(base, "/") && base[1] != '\0') base[strlen(base) - 1] = '\0';
    gchar* p = g_strconcat(base, GTK_SIDE_SOME(TAILS), NULL);
    g_free(base);
    return p;
}

/* "<name>:<text>" with blanks around at times, or a plain text */
static gchar* some_text(AppData* app) {
    if (gtk_side_pick(12) == 0) return NULL;
    const gchar* name = GTK_SIDE_SOME(NAMES);
    GList* list = remote_machine_list(app);
    if (list != NULL && gtk_side_pick(2)) {
        RemoteMachine* rm = g_list_nth_data(list, gtk_side_pick((gint)g_list_length(list)));
        name = rm->name != NULL && rm->name[0] != '\0' ? rm->name : rm->host != NULL ? rm->host : "";
    }
    if (gtk_side_pick(8) == 0) return g_strdup(GTK_SIDE_SOME(TEXTS));
    return g_strdup_printf("%s%s:%s%s", gtk_side_pick(4) == 0 ? "  " : "", name, GTK_SIDE_SOME(TEXTS),
                           gtk_side_pick(4) == 0 ? " \t" : "");
}

static void add_machines(AppData* app) {
    if (gtk_side_pick(4) == 0) {
        /* No name to write it with, mounted above the others */
        RemoteMachine* rm = g_new0(RemoteMachine, 1);
        rm->id = g_strdup("rem_x");
        rm->is_connected = TRUE;
        rm->mount_point = g_strdup(gtk_side_pick(2) ? "/m" : "/");
        remote_machine_add(app, rm);
    }
    gint n = gtk_side_pick(5);
    for (gint i = 0; i < n; i++) {
        RemoteMachine* rm = g_new0(RemoteMachine, 1);
        rm->id = g_strdup_printf("rem_%d", i);
        rm->name = gtk_side_pick(6) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(NAMES));
        gint h = gtk_side_pick(8);
        rm->host = h == 0 ? NULL : g_strdup(h <= 2 ? "" : h % 2 ? "h1" : "srv");
        rm->user = g_strdup("u");
        rm->port = 22;
        rm->remote_path = gtk_side_pick(8) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(ROOTS));
        rm->identity_file = g_strdup("");
        rm->is_connected = gtk_side_pick(4) != 0;
        rm->mount_point = gtk_side_pick(8) == 0 ? NULL : g_strdup(GTK_SIDE_SOME(MOUNTS));
        remote_machine_add(app, rm);
        for (gint k = gtk_side_pick(3); k > 0 && rm->mount_point != NULL; k--) {
            static const gchar* const DISKS[] = {"/mnt/data", "/", "/srv/data/sub", "/opt/", "/mnt/data/x"};
            gchar* local = remote_machine_disk_local(rm, GTK_SIDE_SOME(DISKS));
            g_free(local);
        }
    }
}

/* The machine whose string p is, as "<id>.<field>" */
static gchar* owner(AppData* app, const gchar* p) {
    if (p == NULL) return g_strdup("(null)");
    for (GList* l = remote_machine_list(app); l != NULL; l = l->next) {
        RemoteMachine* rm = l->data;
        if (p == rm->host) return g_strdup_printf("%s.host", rm->id);
        if (p == rm->user) return g_strdup_printf("%s.user", rm->id);
        if (p == rm->identity_file) return g_strdup_printf("%s.key", rm->id);
    }
    return g_strdup_printf("other '%s'", p);
}

static void target_text(GString* r, AppData* app, const SshTarget* t) {
    gchar* h = owner(app, t->host);
    gchar* u = owner(app, t->user);
    gchar* k = owner(app, t->identity_file);
    g_string_append_printf(r, " target %s %s %d %s", h, u, t->port, k);
    g_free(h);
    g_free(u);
    g_free(k);
}

/* Machine paths as the side's folder sees them: the disks' local folders
 * hold the side's runtime folder */
static gchar* plain(const gchar* text) {
    static GRegex* disk;
    if (disk == NULL) disk = g_regex_new("/[^ ]*/remotes/disk-", 0, 0, NULL);
    if (text == NULL) return g_strdup("(null)");
    return g_regex_replace_literal(disk, text, -1, 0, "<remotes>/disk-", 0, NULL);
}

static void run(guint rounds) {
    SshTarget fake = {"fakehost", "u", 22, ""};
    vfs_mount("/v", &fake, "/srv");
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        add_machines(app);
        if (gtk_side_pick(4) != 0) app->current_remote_id = g_strdup_printf("rem_%d", gtk_side_pick(gtk_side_pick(4) == 0 ? 6 : 2));
        GString* st = g_string_new(NULL);
        for (GList* l = remote_machine_list(app); l != NULL; l = l->next) {
            RemoteMachine* rm = l->data;
            g_string_append_printf(st, "%s name %s host %s path %s connected %d mount %s disks %u\n", rm->id, s(rm->name),
                                   s(rm->host), s(rm->remote_path), rm->is_connected, s(rm->mount_point),
                                   rm->disk_mounts != NULL ? rm->disk_mounts->len : 0);
        }
        gchar* label = g_strdup_printf("round %u machines (current %s)", round, s(app->current_remote_id));
        gtk_side_record(label, st->str);
        g_free(label);
        g_string_free(st, TRUE);
        gint steps = 15 + gtk_side_pick(40);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(12);
            GString* r = g_string_new(NULL);
            gchar* path = some_path();
            if (path != NULL && gtk_side_pick(4) == 0) {
                /* a path in a disk of a machine */
                GList* list = remote_machine_list(app);
                RemoteMachine* rm = list != NULL ? g_list_nth_data(list, gtk_side_pick((gint)g_list_length(list))) : NULL;
                if (rm != NULL && rm->disk_mounts != NULL && rm->disk_mounts->len > 0) {
                    RemoteDiskMount* d = g_ptr_array_index(rm->disk_mounts, gtk_side_pick((gint)rm->disk_mounts->len));
                    g_free(path);
                    path = g_strconcat(d->local, gtk_side_pick(2) ? "" : GTK_SIDE_SOME(TAILS), NULL); /* its root often */
                }
            } else if (path != NULL && gtk_side_pick(5) == 0) {
                /* a machine's own folder */
                GList* list = remote_machine_list(app);
                RemoteMachine* rm = list != NULL ? g_list_nth_data(list, gtk_side_pick((gint)g_list_length(list))) : NULL;
                if (rm != NULL && rm->mount_point != NULL) {
                    g_free(path);
                    path = g_strdup(rm->mount_point);
                }
            }
            gchar* pp = plain(path);
            g_string_append_printf(r, "step %d path %s: ", what, pp);
            g_free(pp);
            switch (what) {
            case 0: {
                const gchar* mount = SOME(MOUNTS, 10);
                if (mount != NULL && gtk_side_pick(10) == 0) mount = "";
                const gchar* name = SOME(NAMES, 10);
                const gchar* root = SOME(ROOTS, 6);
                gchar* out = CALL(remote_path_map_to_display)(path, mount, name, root);
                g_string_append_printf(r, "to display %s %s %s: %s", s(mount), s(name), s(root), s(out));
                g_free(out);
                break;
            }
            case 1: {
                const gchar* name = SOME(NAMES, 10);
                /* the text names the machine name (often), or another */
                const gchar* named = name != NULL && gtk_side_pick(2) ? name : GTK_SIDE_SOME(NAMES);
                gchar* text = gtk_side_pick(10) == 0 ? NULL
                                                       : g_strdup_printf("%s%s:%s%s", gtk_side_pick(4) == 0 ? " " : "",
                                                                         named, GTK_SIDE_SOME(TEXTS),
                                                                         gtk_side_pick(4) == 0 ? "\n" : "");
                if (text != NULL && gtk_side_pick(8) == 0) {
                    g_free(text);
                    text = g_strdup(GTK_SIDE_SOME(TEXTS));
                }
                const gchar* mount = SOME(MOUNTS, 10);
                if (mount != NULL && gtk_side_pick(10) == 0) mount = "";
                const gchar* root = SOME(ROOTS, 6);
                if (gtk_side_pick(4) == 0) { /* a text that starts as the root does, past it or not */
                    static const gchar* const PRE[] = {"/srv", "/srv/data"};
                    static const gchar* const MORE[] = {"x", "abase/y", "/b", "", "/"};
                    root = GTK_SIDE_SOME(PRE);
                    g_free(text);
                    text = g_strdup_printf("%s:%s%s", name != NULL ? name : "srv", root, GTK_SIDE_SOME(MORE));
                }
                gchar* out = (gchar*)"unset";
                gboolean with = gtk_side_pick(6) != 0;
                gboolean ok = CALL(remote_path_map_from_display)(text, mount, name, root, with ? &out : NULL);
                g_string_append_printf(r, "from display '%s' %s %s %s: %d %s", s(text), s(mount), s(name), s(root), ok,
                                       with ? s(out) : "-");
                if (with) g_free(out);
                g_free(text);
                break;
            }
            case 2: {
                gchar* out = CALL(remote_path_display)(gtk_side_pick(12) == 0 ? NULL : app, path);
                gchar* o = plain(out);
                g_string_append_printf(r, "display %s", o);
                g_free(o);
                g_free(out);
                break;
            }
            case 3: {
                gchar* out = CALL(remote_path_display_name)(app, path);
                g_string_append_printf(r, "name %s", s(out));
                g_free(out);
                break;
            }
            case 4: {
                gchar* out = CALL(remote_path_display_parent)(app, path);
                gchar* o = plain(out);
                g_string_append_printf(r, "parent %s", o);
                g_free(o);
                g_free(out);
                break;
            }
            case 5:
            case 6: {
                gchar* text = some_text(app);
                gchar* out = (gchar*)"unset";
                gboolean with = gtk_side_pick(6) != 0;
                gboolean ok = CALL(remote_path_parse)(app, text, with ? &out : NULL);
                gchar* o = with ? plain(out) : g_strdup("-");
                g_string_append_printf(r, "parse '%s': %d %s", s(text), ok, o);
                g_free(o);
                if (with) g_free(out);
                g_free(text);
                break;
            }
            case 7:
            case 8: {
                SshTarget t = {"unset", "unset", -1, "unset"};
                gchar* remote = (gchar*)"unset";
                gchar* machine = (gchar*)"unset";
                gboolean wt = gtk_side_pick(4) != 0, wr = gtk_side_pick(4) != 0, wm = gtk_side_pick(4) != 0;
                gboolean ok = CALL(remote_path_locate)(app, path, wt ? &t : NULL, wr ? &remote : NULL, wm ? &machine : NULL);
                g_string_append_printf(r, "locate %d remote %s machine %s", ok, wr ? s(remote) : "-", wm ? s(machine) : "-");
                if (wt) target_text(r, app, &t);
                if (wr) g_free(remote);
                if (wm) g_free(machine);
                break;
            }
            case 9: {
                SshTarget t = {"unset", "unset", -1, "unset"};
                gchar* machine = (gchar*)"unset";
                gboolean wt = gtk_side_pick(4) != 0, wm = gtk_side_pick(4) != 0;
                gboolean ok = CALL(remote_path_active)(gtk_side_pick(12) == 0 ? NULL : app, wt ? &t : NULL,
                                                       wm ? &machine : NULL);
                g_string_append_printf(r, "active %d machine %s", ok, wm ? s(machine) : "-");
                if (wt) target_text(r, app, &t);
                if (wm) g_free(machine);
                break;
            }
            case 11:
                /* every machine's folders: its mount (and with a '/'), its disks */
                for (GList* l = remote_machine_list(app); l != NULL; l = l->next) {
                    RemoteMachine* rm = l->data;
                    const gchar* local;
                    for (guint k = 0; remote_machine_mount_nth(rm, k, &local, NULL); k++) {
                        gchar* with = g_strconcat(local, "/", NULL);
                        const gchar* const at[] = {local, with};
                        for (guint j = 0; j < 2; j++) {
                            gchar* name = CALL(remote_path_display_name)(app, at[j]);
                            gchar* parent = CALL(remote_path_display_parent)(app, at[j]);
                            gchar* shown = CALL(remote_path_map_to_display)(at[j], local, "n", rm->remote_path);
                            gchar* pp = plain(parent);
                            g_string_append_printf(r, "[%s %u %u: %s %s %s]", rm->id, k, j, s(name), pp, s(shown));
                            g_free(pp);
                            g_free(name);
                            g_free(parent);
                            g_free(shown);
                        }
                        g_free(with);
                        /* its root written back, and below it */
                        const gchar* root = rm->remote_path != NULL && rm->remote_path[0] != '\0' ? rm->remote_path : "~";
                        gchar* texts[] = {g_strconcat("n:", root, NULL), g_strconcat("n:", root, "/x", NULL)};
                        for (guint j = 0; j < 2; j++) {
                            gchar* out = NULL;
                            gboolean ok = CALL(remote_path_map_from_display)(texts[j], local, "n", rm->remote_path, &out);
                            gchar* o = plain(out);
                            g_string_append_printf(r, "[%s: %d %s]", texts[j], ok, o);
                            g_free(o);
                            g_free(out);
                            g_free(texts[j]);
                        }
                    }
                }
                break;
            default: {
                const gchar* p = gtk_side_pick(3) == 0 ? "/v/x" : path;
                gboolean ok = CALL(remote_path_refuse)(app, p, gtk_side_pick(2) ? "Not on remote machines" : "No");
                gboolean undo = FALSE;
                guint serial = 0;
                const gchar* notice = app_notice_get(app, &undo, &serial);
                g_string_append_printf(r, "refuse %s: %d notice %s undo %d serial %u", s(p), ok, s(notice), undo, serial);
                break;
            }
            }
            g_free(path);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, r->str);
            g_free(label);
            g_string_free(r, TRUE);
        }
        /* Disconnected first: remote_free() unmounts the folders of the
         * connected ones (and "/" is a mount point) */
        for (GList* l = remote_machine_list(app); l != NULL; l = l->next) ((RemoteMachine*)l->data)->is_connected = FALSE;
        remote_free(app);
        app_events_free(app);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "remote_path", run);
}
