/* Fake disks for the tests of local_machine (tests/test_local_machine.c,
 * tools/rust_diff/diff_local_machine.c): a GVolumeMonitor whose mounts and
 * volumes the test sets (fake_disk_add()), handed out by the test's
 * __wrap_g_volume_monitor_get() (-Wl,--wrap=g_volume_monitor_get), and
 * GMount / GVolume objects that mount, unmount and eject in the main loop,
 * or fail (fake_disk_fail: 1 an error, 2 G_IO_ERROR_FAILED_HANDLED). What
 * they were asked is appended to fake_disk_log. */
#ifndef FAKE_VOLUMES_H
#define FAKE_VOLUMES_H

#include <gio/gio.h>

static GString* fake_disk_log;
static gint fake_disk_fail;
static GList* fake_mounts;  /* FakeMount*, referenced */
static GList* fake_volumes; /* FakeVolume*, referenced */
static GVolumeMonitor* fake_monitor;

typedef struct _FakeVolume FakeVolume;

typedef struct {
    GObject parent;
    gchar* name;
    gchar* path;
    gchar* icon;
    gboolean can_unmount;
    gboolean can_eject;
    FakeVolume* volume; /* not referenced, NULL for none */
} FakeMount;

struct _FakeVolume {
    GObject parent;
    gchar* name;
    gchar* uuid;
    gchar* device;
    gchar* icon;
    gchar* mount_path; /* where it mounts */
    gboolean can_mount;
    gboolean can_eject;
    FakeMount* mount; /* not referenced, NULL when not mounted */
};

typedef struct {
    GObjectClass parent_class;
} FakeMountClass;
typedef struct {
    GObjectClass parent_class;
} FakeVolumeClass;
typedef struct {
    GVolumeMonitor parent;
} FakeMonitor;
typedef struct {
    GVolumeMonitorClass parent_class;
} FakeMonitorClass;

static GType fake_mount_get_type(void);
static GType fake_volume_get_type(void);
static GType fake_monitor_get_type(void);

static void fake_mount_iface_init(GMountIface* iface);
static void fake_volume_iface_init(GVolumeIface* iface);

G_DEFINE_TYPE_WITH_CODE(FakeMount, fake_mount, G_TYPE_OBJECT, G_IMPLEMENT_INTERFACE(G_TYPE_MOUNT, fake_mount_iface_init))
G_DEFINE_TYPE_WITH_CODE(FakeVolume, fake_volume, G_TYPE_OBJECT,
                        G_IMPLEMENT_INTERFACE(G_TYPE_VOLUME, fake_volume_iface_init))

static void fake_mount_finalize(GObject* o) {
    FakeMount* m = (FakeMount*)o;
    g_free(m->name);
    g_free(m->path);
    g_free(m->icon);
    G_OBJECT_CLASS(fake_mount_parent_class)->finalize(o);
}

static void fake_mount_class_init(FakeMountClass* klass) {
    G_OBJECT_CLASS(klass)->finalize = fake_mount_finalize;
}

static void fake_mount_init(FakeMount* m) {
    (void)m;
}

static GFile* fake_mount_get_root(GMount* mount) {
    FakeMount* m = (FakeMount*)mount;
    return m->path != NULL ? g_file_new_for_path(m->path) : g_file_new_for_uri("sftp://host/x");
}

static gchar* fake_mount_get_name(GMount* mount) {
    return g_strdup(((FakeMount*)mount)->name);
}

static GIcon* fake_mount_get_icon(GMount* mount) {
    return g_themed_icon_new(((FakeMount*)mount)->icon);
}

static gchar* fake_mount_get_uuid(GMount* mount) {
    (void)mount;
    return NULL;
}

static GVolume* fake_mount_get_volume(GMount* mount) {
    FakeMount* m = (FakeMount*)mount;
    return m->volume != NULL ? g_object_ref(G_VOLUME(m->volume)) : NULL;
}

static GDrive* fake_mount_get_drive(GMount* mount) {
    (void)mount;
    return NULL;
}

static gboolean fake_mount_can_unmount(GMount* mount) {
    return ((FakeMount*)mount)->can_unmount;
}

static gboolean fake_mount_can_eject(GMount* mount) {
    return ((FakeMount*)mount)->can_eject;
}

/* The mount gone: out of the list, its volume not mounted */
static void fake_mount_remove(FakeMount* m) {
    GList* l = g_list_find(fake_mounts, m);
    if (l == NULL) return;
    fake_mounts = g_list_delete_link(fake_mounts, l);
    if (m->volume != NULL) m->volume->mount = NULL;
    g_signal_emit_by_name(fake_monitor, "mount-removed", m);
    g_object_unref(m);
}

static void fake_task_finish(GTask* task, const gchar* what) {
    if (fake_disk_fail == 2) {
        g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_FAILED_HANDLED, "handled");
    } else if (fake_disk_fail == 1) {
        g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_BUSY, "%s: target is busy", what);
    } else {
        g_task_return_boolean(task, TRUE);
    }
    g_object_unref(task);
}

static void fake_mount_unmount_op(GMount* mount, GMountUnmountFlags flags, GMountOperation* op, GCancellable* cancel,
                                  GAsyncReadyCallback callback, gpointer data) {
    (void)flags;
    FakeMount* m = (FakeMount*)mount;
    g_string_append_printf(fake_disk_log, "[unmount %s op %d]", m->name, op != NULL);
    GTask* task = g_task_new(mount, cancel, callback, data);
    if (fake_disk_fail == 0) fake_mount_remove(m);
    fake_task_finish(task, "unmount");
}

static void fake_mount_eject_op(GMount* mount, GMountUnmountFlags flags, GMountOperation* op, GCancellable* cancel,
                                GAsyncReadyCallback callback, gpointer data) {
    (void)flags;
    FakeMount* m = (FakeMount*)mount;
    g_string_append_printf(fake_disk_log, "[eject %s op %d]", m->name, op != NULL);
    GTask* task = g_task_new(mount, cancel, callback, data);
    if (fake_disk_fail == 0) fake_mount_remove(m);
    fake_task_finish(task, "eject");
}

static gboolean fake_finish(gpointer object, GAsyncResult* res, GError** error) {
    (void)object;
    return g_task_propagate_boolean(G_TASK(res), error);
}

static void fake_mount_iface_init(GMountIface* iface) {
    iface->get_root = fake_mount_get_root;
    iface->get_name = fake_mount_get_name;
    iface->get_icon = fake_mount_get_icon;
    iface->get_uuid = fake_mount_get_uuid;
    iface->get_volume = fake_mount_get_volume;
    iface->get_drive = fake_mount_get_drive;
    iface->can_unmount = fake_mount_can_unmount;
    iface->can_eject = fake_mount_can_eject;
    iface->unmount_with_operation = fake_mount_unmount_op;
    iface->unmount_with_operation_finish = (gboolean(*)(GMount*, GAsyncResult*, GError**))fake_finish;
    iface->eject_with_operation = fake_mount_eject_op;
    iface->eject_with_operation_finish = (gboolean(*)(GMount*, GAsyncResult*, GError**))fake_finish;
}

static void fake_volume_finalize(GObject* o) {
    FakeVolume* v = (FakeVolume*)o;
    g_free(v->name);
    g_free(v->uuid);
    g_free(v->device);
    g_free(v->icon);
    g_free(v->mount_path);
    G_OBJECT_CLASS(fake_volume_parent_class)->finalize(o);
}

static void fake_volume_class_init(FakeVolumeClass* klass) {
    G_OBJECT_CLASS(klass)->finalize = fake_volume_finalize;
}

static void fake_volume_init(FakeVolume* v) {
    (void)v;
}

static gchar* fake_volume_get_name(GVolume* volume) {
    return g_strdup(((FakeVolume*)volume)->name);
}

static GIcon* fake_volume_get_icon(GVolume* volume) {
    return g_themed_icon_new(((FakeVolume*)volume)->icon);
}

static gchar* fake_volume_get_uuid(GVolume* volume) {
    return g_strdup(((FakeVolume*)volume)->uuid);
}

static GDrive* fake_volume_get_drive(GVolume* volume) {
    (void)volume;
    return NULL;
}

static GMount* fake_volume_get_mount(GVolume* volume) {
    FakeVolume* v = (FakeVolume*)volume;
    return v->mount != NULL ? g_object_ref(G_MOUNT(v->mount)) : NULL;
}

static gboolean fake_volume_can_mount(GVolume* volume) {
    return ((FakeVolume*)volume)->can_mount;
}

static gboolean fake_volume_can_eject(GVolume* volume) {
    return ((FakeVolume*)volume)->can_eject;
}

static gchar* fake_volume_get_identifier(GVolume* volume, const gchar* kind) {
    FakeVolume* v = (FakeVolume*)volume;
    return g_strcmp0(kind, G_VOLUME_IDENTIFIER_KIND_UNIX_DEVICE) == 0 ? g_strdup(v->device) : NULL;
}

static FakeMount* fake_mount_new(const gchar* name, const gchar* path, const gchar* icon, gboolean can_unmount,
                                 gboolean can_eject, FakeVolume* volume) {
    FakeMount* m = g_object_new(fake_mount_get_type(), NULL);
    m->name = g_strdup(name);
    m->path = g_strdup(path);
    m->icon = g_strdup(icon);
    m->can_unmount = can_unmount;
    m->can_eject = can_eject;
    m->volume = volume;
    fake_mounts = g_list_append(fake_mounts, m);
    return m;
}

static void fake_volume_mount(GVolume* volume, GMountMountFlags flags, GMountOperation* op, GCancellable* cancel,
                              GAsyncReadyCallback callback, gpointer data) {
    (void)flags;
    FakeVolume* v = (FakeVolume*)volume;
    g_string_append_printf(fake_disk_log, "[mount %s op %d]", v->name, op != NULL);
    GTask* task = g_task_new(volume, cancel, callback, data);
    if (fake_disk_fail == 0 && v->mount == NULL) {
        v->mount = fake_mount_new(v->name, v->mount_path, v->icon, TRUE, v->can_eject, v);
        g_signal_emit_by_name(fake_monitor, "mount-added", v->mount);
    }
    fake_task_finish(task, "mount");
}

static gboolean fake_volume_mount_finish(GVolume* volume, GAsyncResult* res, GError** error) {
    return fake_finish(volume, res, error);
}

static void fake_volume_iface_init(GVolumeIface* iface) {
    iface->get_name = fake_volume_get_name;
    iface->get_icon = fake_volume_get_icon;
    iface->get_uuid = fake_volume_get_uuid;
    iface->get_drive = fake_volume_get_drive;
    iface->get_mount = fake_volume_get_mount;
    iface->can_mount = fake_volume_can_mount;
    iface->can_eject = fake_volume_can_eject;
    iface->get_identifier = fake_volume_get_identifier;
    iface->mount_fn = fake_volume_mount;
    iface->mount_finish = fake_volume_mount_finish;
}

G_DEFINE_TYPE(FakeMonitor, fake_monitor, G_TYPE_VOLUME_MONITOR)

static GList* fake_monitor_list(GList* list) {
    return g_list_copy_deep(list, (GCopyFunc)(void (*)(void))g_object_ref, NULL);
}

static GList* fake_monitor_get_mounts(GVolumeMonitor* monitor) {
    (void)monitor;
    return fake_monitor_list(fake_mounts);
}

static GList* fake_monitor_get_volumes(GVolumeMonitor* monitor) {
    (void)monitor;
    return fake_monitor_list(fake_volumes);
}

static GList* fake_monitor_get_drives(GVolumeMonitor* monitor) {
    (void)monitor;
    return NULL;
}

static void fake_monitor_class_init(FakeMonitorClass* klass) {
    GVolumeMonitorClass* vm = G_VOLUME_MONITOR_CLASS(klass);
    vm->get_mounts = fake_monitor_get_mounts;
    vm->get_volumes = fake_monitor_get_volumes;
    vm->get_connected_drives = fake_monitor_get_drives;
}

static void fake_monitor_init(FakeMonitor* m) {
    (void)m;
}

GVolumeMonitor* __wrap_g_volume_monitor_get(void);
GVolumeMonitor* __wrap_g_volume_monitor_get(void) {
    if (fake_monitor == NULL) {
        fake_monitor = g_object_new(fake_monitor_get_type(), NULL);
        fake_disk_log = g_string_new(NULL);
    }
    return g_object_ref(fake_monitor);
}

/* A mounted disk (with a volume when volume_name is not NULL) */
static FakeMount* fake_disk_add_mount(const gchar* name, const gchar* path, const gchar* icon, gboolean can_unmount,
                                      gboolean can_eject, const gchar* volume_device) {
    g_object_unref(__wrap_g_volume_monitor_get());
    FakeVolume* v = NULL;
    if (volume_device != NULL) {
        v = g_object_new(fake_volume_get_type(), NULL);
        v->name = g_strdup(name);
        v->device = g_strdup(volume_device);
        v->icon = g_strdup(icon);
        v->mount_path = g_strdup(path);
        v->can_mount = TRUE;
        v->can_eject = can_eject;
        fake_volumes = g_list_append(fake_volumes, v);
    }
    FakeMount* m = fake_mount_new(name, path, icon, can_unmount, can_eject, v);
    if (v != NULL) v->mount = m;
    return m;
}

/* A disk not mounted that mounts at mount_path */
static FakeVolume* fake_disk_add_volume(const gchar* name, const gchar* uuid, const gchar* device, const gchar* icon,
                                        const gchar* mount_path, gboolean can_mount, gboolean can_eject) {
    g_object_unref(__wrap_g_volume_monitor_get());
    FakeVolume* v = g_object_new(fake_volume_get_type(), NULL);
    v->name = g_strdup(name);
    v->uuid = g_strdup(uuid);
    v->device = g_strdup(device);
    v->icon = g_strdup(icon);
    v->mount_path = g_strdup(mount_path);
    v->can_mount = can_mount;
    v->can_eject = can_eject;
    fake_volumes = g_list_append(fake_volumes, v);
    return v;
}

/* No disk any more */
static void fake_disk_clear(void) {
    for (GList* l = fake_volumes; l != NULL; l = l->next) ((FakeVolume*)l->data)->mount = NULL;
    for (GList* l = fake_mounts; l != NULL; l = l->next) ((FakeMount*)l->data)->volume = NULL;
    g_list_free_full(fake_mounts, g_object_unref);
    g_list_free_full(fake_volumes, g_object_unref);
    fake_mounts = NULL;
    fake_volumes = NULL;
    fake_disk_fail = 0;
    if (fake_disk_log != NULL) g_string_truncate(fake_disk_log, 0);
}

#endif /* FAKE_VOLUMES_H */
