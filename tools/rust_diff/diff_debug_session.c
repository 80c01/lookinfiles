/* Differential test of debug_session (tools/rust_difftest.sh
 * src/debug/debug_session.c HEAD, with EXTRA_LDFLAGS="-Wl,--wrap=editor_open_at
 * -Wl,--wrap=editor_save_current"), on the
 * frame of gtk_side.h, against a fake debug adapter.
 *
 * Each side has its folder: bin/ (the fake adapter, a Python script written
 * here, as lldb-dap or gdb, or neither, and as python3; its ways in
 * bin/mode.json, the requests it got in bin/dap.log), a project (.git,
 * main.c, util.c, app.py, sub/other.py, readme.txt, prog: an ELF start,
 * executable; a .venv with or without debugpy, or none) and the
 * configuration folder (XDG_CONFIG_HOME, its debug.ini written each round:
 * the program, arguments, folder, environment, Python, module, checks,
 * each right or wrong). PATH is bin/ only.
 *
 * Each round: a window (the dialog overlay, the preview notebook for the
 * Debug tab, the editor views of the tabs: text views with a live gutter),
 * fake EditorTabs of the files (and one without a path, one of a file
 * gone),
 * debug_init(). Random steps: F9 on a line, a click in a gutter's mark
 * column, lines inserted or deleted above the breakpoints, a tab closed
 * and opened again (a new buffer of its file), the keys (F5
 * with each modifier, F6, F10, F11, Shift+F11, with a tab or none), the
 * Debug tab's buttons, a frame chosen, a variable unfolded, an expression
 * entered, debug_stop(), the adapter's ways changed (failures of each
 * request, the stack's frames, no thread in the stop, no answer to
 * disconnect: the 2 s wait), the build's result, a tab modified. The
 * program asked (a compiled project without its program, or Ctrl+F5) is
 * answered: the program typed (right, missing, a folder), the arguments
 * (an open quote), OK or Cancel, then Cancel when it stays open.
 * editor_open_at() finds the fake tab of the path (logged),
 * editor_save_current() logs. The build is the real task runner's
 * (task_run_build_then() is Rust: not wrapped) on the project's
 * .lookinfiles/tasks.toml: /bin/true, /bin/false or no task, as chosen.
 *
 * After each step the adapter and the session are let settle (the session
 * ended, or its adapter, a running child of the side, waiting in its state
 * file with nothing left to read either way and not told to go, and the
 * same with the requests it got for 700 ms), then compared: the Debug tab's widget tree and console,
 * each gutter as rendered, the current line's tag ranges in each buffer,
 * the cursor lines, the calls logged, the requests the adapter got since
 * the last step, the dialogs shown, the window's notice, debug_active();
 * at the end of the round debug.ini once debug_free() ran, every message
 * logged. The folders show as W and CFG.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "debug/debug_session.h"
#include "debug/debug_config.h"
#include "debug/debug_tab.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "tasks/task_run.h"
#include "widgets/diff_gutter.h"
#include "widgets/dialog.h"
#include "gtk_side.h"
#include "widget_dump.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <utime.h>
#include <fcntl.h>
#include <sys/ioctl.h>
#include <unistd.h>

void c_debug_init(AppData* app);
void c_debug_free(AppData* app);
gboolean c_debug_handle_key(AppData* app, EditorTab* tab, guint keyval, GdkModifierType state);
void c_debug_start_or_continue(AppData* app, EditorTab* tab);
void c_debug_choose_and_start(AppData* app, EditorTab* tab);
void c_debug_stop(AppData* app);
void c_debug_toggle_breakpoint(AppData* app, EditorTab* tab);
gboolean c_debug_active(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* The fake adapter (bin/mode.json: its ways; bin/dap.log: the requests;
 * bin/dap.state: busy, idle or exited) */
#define FAKE_DAP_PY \
    "#!/usr/bin/python3 -I\n" \
    "import json, os, select, sys, time\n" \
    "# The fake debug adapter of diff_debug_session.c: its ways in mode.json\n" \
    "# beside it, the requests it gets logged in dap.log, \"busy\" / \"idle\" /\n" \
    "# \"exited\" in dap.state (whether it may still answer)\n" \
    "HERE = os.path.dirname(os.path.realpath(__file__))\n" \
    "MODE = json.load(open(os.path.join(HERE, \"mode.json\")))\n" \
    "seq = 0\n" \
    "stops = 0\n" \
    "def state(s):\n" \
    "    with open(os.path.join(HERE, \"dap.state\"), \"w\") as f:\n" \
    "        f.write(s)\n" \
    "def log(line):\n" \
    "    with open(os.path.join(HERE, \"dap.log\"), \"a\") as f:\n" \
    "        f.write(line + \"\\n\")\n" \
    "def read():\n" \
    "    length = None\n" \
    "    while True:\n" \
    "        line = sys.stdin.buffer.readline()\n" \
    "        if not line:\n" \
    "            return None\n" \
    "        line = line.strip()\n" \
    "        if not line:\n" \
    "            break\n" \
    "        if line.lower().startswith(b\"content-length:\"):\n" \
    "            length = int(line.split(b\":\")[1])\n" \
    "    return json.loads(sys.stdin.buffer.read(length))\n" \
    "def write(msg):\n" \
    "    global seq\n" \
    "    seq += 1\n" \
    "    msg[\"seq\"] = seq\n" \
    "    body = json.dumps(msg).encode()\n" \
    "    sys.stdout.buffer.write(b\"Content-Length: %d\\r\\n\\r\\n\" % len(body) + body)\n" \
    "    sys.stdout.buffer.flush()\n" \
    "def respond(req, body=None, success=True, message=None):\n" \
    "    msg = {\"type\": \"response\", \"request_seq\": req[\"seq\"], \"command\": req[\"command\"], \"success\": success}\n" \
    "    if body is not None:\n" \
    "        msg[\"body\"] = body\n" \
    "    if message is not None:\n" \
    "        msg[\"message\"] = message\n" \
    "    write(msg)\n" \
    "def event(name, body=None):\n" \
    "    msg = {\"type\": \"event\", \"event\": name}\n" \
    "    if body is not None:\n" \
    "        msg[\"body\"] = body\n" \
    "    write(msg)\n" \
    "def shown_args(args):\n" \
    "    a = dict(args)\n" \
    "    env = a.get(\"env\")\n" \
    "    if isinstance(env, list):\n" \
    "        a[\"env\"] = sorted(e for e in env if e.startswith((\"DBG\", \"VIRTUAL_ENV\", \"PATH=\")))\n" \
    "        a[\"env_n\"] = len(env) > 20\n" \
    "    elif isinstance(env, dict):\n" \
    "        a[\"env\"] = sorted(k + \"=\" + v for k, v in env.items() if k.startswith((\"DBG\", \"VIRTUAL_ENV\", \"PATH\")))\n" \
    "    return json.dumps(a, sort_keys=True)\n" \
    "def stop(reason, line):\n" \
    "    global stops\n" \
    "    stops += 1\n" \
    "    body = {\"reason\": reason, \"allThreadsStopped\": True}\n" \
    "    if MODE[\"thread\"]:\n" \
    "        body[\"threadId\"] = 1\n" \
    "    if MODE[\"text\"]:\n" \
    "        body[\"text\"] = \"stop %d\" % stops\n" \
    "    event(\"stopped\", body)\n" \
    "state(\"busy\")\n" \
    "with open(os.path.join(HERE, \"dap.pid\"), \"w\") as f:\n" \
    "    f.write(str(os.getpid()))\n" \
    "if MODE[\"stderr\"]:\n" \
    "    sys.stderr.write(\"fake-dap ready\\n\")\n" \
    "    sys.stderr.flush()\n" \
    "    time.sleep(0.15)\n" \
    "line = MODE[\"line\"]\n" \
    "while True:\n" \
    "    if not select.select([sys.stdin], [], [], 0.03)[0]:\n" \
    "        state(\"idle\")\n" \
    "    req = read()\n" \
    "    state(\"busy\")\n" \
    "    if req is None:\n" \
    "        break\n" \
    "    if req.get(\"type\") != \"request\":\n" \
    "        continue\n" \
    "    cmd = req.get(\"command\")\n" \
    "    args = req.get(\"arguments\") or {}\n" \
    "    log(\"%s %s\" % (cmd, shown_args(args)))\n" \
    "    if cmd == \"initialize\":\n" \
    "        if MODE[\"init_fail\"]:\n" \
    "            respond(req, success=False, message=\"no init\" if MODE[\"init_fail\"] == 1 else \"\")\n" \
    "            continue\n" \
    "        respond(req, {\"supportsConfigurationDoneRequest\": bool(MODE[\"caps_done\"])})\n" \
    "    elif cmd == \"launch\":\n" \
    "        if MODE[\"launch_fail\"]:\n" \
    "            respond(req, success=False, message=\"cannot launch\")\n" \
    "            continue\n" \
    "        respond(req)\n" \
    "        event(\"initialized\")\n" \
    "        if not MODE[\"caps_done\"]:\n" \
    "            stop(\"entry\", line)\n" \
    "    elif cmd == \"setBreakpoints\":\n" \
    "        lines = [b[\"line\"] for b in args.get(\"breakpoints\", [])]\n" \
    "        if MODE[\"bp_fail\"]:\n" \
    "            respond(req, success=False, message=\"no breakpoints\")\n" \
    "            continue\n" \
    "        respond(req, {\"breakpoints\": [{\"verified\": l < 20 and l % 3 != 2, \"line\": l} for l in lines]})\n" \
    "        late = [l for l in lines if l >= 20 and l % 2 == 0]\n" \
    "        if late:\n" \
    "            event(\"breakpoint\", {\"reason\": \"changed\", \"breakpoint\": {\"verified\": True, \"line\": late[0], \"source\": {\"path\": args[\"source\"][\"path\"]}}})\n" \
    "    elif cmd == \"configurationDone\":\n" \
    "        respond(req, success=not MODE[\"config_fail\"])\n" \
    "        stop(\"breakpoint\", line)\n" \
    "    elif cmd == \"threads\":\n" \
    "        respond(req, {\"threads\": [{\"id\": 7, \"name\": \"main\"}, {\"id\": 8, \"name\": \"other\"}]} if MODE[\"threads\"] else {\"threads\": []})\n" \
    "    elif cmd == \"stackTrace\":\n" \
    "        kind = MODE[\"stack\"]\n" \
    "        src = {\"path\": MODE[\"src\"]}\n" \
    "        if kind == 0:\n" \
    "            frames = [{\"id\": 100, \"name\": \"main\", \"line\": line, \"column\": 1, \"source\": src},\n" \
    "                      {\"id\": 101, \"name\": \"_start\", \"line\": 0, \"column\": 0}]\n" \
    "        elif kind == 1:\n" \
    "            frames = [{\"id\": 200, \"name\": \"memcpy\", \"line\": 0, \"column\": 0},\n" \
    "                      {\"id\": 201, \"name\": \"work\", \"line\": line + 2, \"column\": 1, \"source\": {\"path\": MODE[\"missing\"]}},\n" \
    "                      {\"id\": 202, \"name\": \"main\", \"line\": line, \"column\": 1, \"source\": src}]\n" \
    "        elif kind == 2:\n" \
    "            frames = [{\"id\": 300, \"name\": \"lib\", \"line\": 4, \"column\": 0, \"source\": {\"path\": MODE[\"missing\"]}}]\n" \
    "        else:\n" \
    "            respond(req, success=False, message=\"no stack\" if kind == 3 else None)\n" \
    "            continue\n" \
    "        respond(req, {\"stackFrames\": frames})\n" \
    "    elif cmd == \"scopes\":\n" \
    "        respond(req, {\"scopes\": [{\"name\": \"Locals\", \"variablesReference\": 10, \"expensive\": False},\n" \
    "                                 {\"name\": \"Registers\", \"variablesReference\": 20, \"expensive\": False},\n" \
    "                                 {\"name\": \"Globals\", \"variablesReference\": 30, \"expensive\": True},\n" \
    "                                 {\"name\": \"Empty\", \"variablesReference\": 99, \"expensive\": False}]})\n" \
    "    elif cmd == \"variables\":\n" \
    "        ref = args.get(\"variablesReference\")\n" \
    "        if ref == 30:\n" \
    "            respond(req, success=False, message=\"no globals\")\n" \
    "        elif ref == 99:\n" \
    "            respond(req, {\"variables\": []})\n" \
    "        else:\n" \
    "            respond(req, {\"variables\": [\n" \
    "                {\"name\": \"x%d\" % ref, \"value\": \"42\", \"type\": \"int\", \"variablesReference\": 0},\n" \
    "                {\"name\": \"p\", \"value\": \"{...}\", \"type\": \"\", \"variablesReference\": ref + 1 if ref < 13 else 0},\n" \
    "                {\"name\": \"s\", \"value\": \"\\\"a\\\\xffb\\\"\", \"variablesReference\": 0}]})\n" \
    "    elif cmd == \"evaluate\":\n" \
    "        e = args.get(\"expression\", \"\")\n" \
    "        if e == \"fail\":\n" \
    "            respond(req, success=False, message=\"cannot evaluate\")\n" \
    "        else:\n" \
    "            respond(req, {\"result\": e[::-1] + \" @\" + str(args.get(\"frameId\")) + \" \" + args.get(\"context\", \"\"), \"variablesReference\": 0})\n" \
    "    elif cmd in (\"continue\", \"next\", \"stepIn\", \"stepOut\"):\n" \
    "        if MODE[\"resume_fail\"]:\n" \
    "            respond(req, success=False, message=\"\")\n" \
    "            continue\n" \
    "        respond(req, {\"allThreadsContinued\": True})\n" \
    "        if cmd == \"continue\" and stops % 3 == 2:\n" \
    "            event(\"output\", {\"category\": \"stdout\", \"output\": \"hello\\n\"})\n" \
    "            event(\"output\", {\"category\": \"stderr\", \"output\": \"warn\\n\"})\n" \
    "            event(\"output\", {\"category\": \"console\", \"output\": \"info\\n\"})\n" \
    "            event(\"output\", {\"category\": \"telemetry\", \"output\": \"tel\\n\"})\n" \
    "            event(\"output\", {\"category\": \"important\", \"output\": \"imp\\n\"})\n" \
    "            event(\"output\", {\"output\": \"plain\\n\"})\n" \
    "            event(\"exited\", {\"exitCode\": 3})\n" \
    "            event(\"terminated\")\n" \
    "        elif cmd == \"continue\" and stops % 3 == 1:\n" \
    "            event(\"continued\", {\"threadId\": 1})\n" \
    "        else:\n" \
    "            line += 1\n" \
    "            stop(\"step\", line)\n" \
    "    elif cmd == \"pause\":\n" \
    "        respond(req)\n" \
    "        stop(\"pause\", line)\n" \
    "    elif cmd == \"disconnect\":\n" \
    "        if MODE[\"disconnect\"] == 0:\n" \
    "            respond(req)\n" \
    "            break\n" \
    "        elif MODE[\"disconnect\"] == 1:\n" \
    "            respond(req, success=False, message=\"busy\")\n" \
    "        # 2: no answer\n" \
    "    else:\n" \
    "        respond(req, success=False, message=\"unknown command \" + str(cmd))\n" \
    "state(\"exited\")\n"

static gchar* work; /* the side's folder */
static gchar* cfg;  /* the configuration folder */
static GString* calls;
static gint build_result; /* TASK_RUN_* the build ends with */

#define N_TABS 7
static const gchar* const TAB_PATHS[N_TABS] = {
    "proj/main.c", "proj/util.c", "proj/app.py", "proj/sub/other.py", "proj/readme.txt", NULL, "proj/gone.cpp",
};

typedef struct {
    GtkWidget* win;
    AppData* app;
    EditorTab tabs[N_TABS];
    gsize log_seen; /* bytes of dap.log compared */
    GString* dialogs;
    gint answer;    /* the dialog's answer: 0 OK with the program, 1 OK missing, 2 a folder, 3 open quote, 4 Cancel */
} World;

static World* world;

/* --- Text with the side's folders masked --- */

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** a = g_strsplit(text, cfg, -1);
    gchar* t = g_strjoinv("CFG", a);
    g_strfreev(a);
    a = g_strsplit(t, work, -1);
    g_free(t);
    t = g_strjoinv("W", a);
    g_strfreev(a);
    return t;
}

static gchar* in_work(const gchar* rel) {
    return g_build_filename(work, rel, NULL);
}

static void put(const gchar* rel, const gchar* text) {
    gchar* path = in_work(rel);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0755);
    g_file_set_contents(path, text, -1, NULL);
    g_free(dir);
    g_free(path);
}

/* --- The wrapped functions --- */

static EditorTab* tab_of_path(const gchar* path) {
    if (path == NULL || world == NULL) return NULL;
    gchar* canon = g_canonicalize_filename(path, NULL);
    EditorTab* found = NULL;
    for (gint i = 0; i < N_TABS && found == NULL; i++) {
        if (world->tabs[i].path != NULL && strcmp(world->tabs[i].path, canon) == 0) found = &world->tabs[i];
    }
    g_free(canon);
    return found;
}

EditorTab* __real_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index) {
    gchar* m = masked(path);
    EditorTab* tab = tab_of_path(path);
    g_string_append_printf(calls, "[open %s %d %d -> %d]", m, line, index, tab != NULL ? (gint)(tab - world->tabs) : -1);
    g_free(m);
    if (tab != NULL) {
        app->last_focused_editor = tab;
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_line(tab->buffer, &it, line);
        gtk_text_buffer_place_cursor(tab->buffer, &it);
    }
    return tab;
}

gboolean __real_editor_save_current(AppData* app);
gboolean __wrap_editor_save_current(AppData* app) {
    EditorTab* tab = app->last_focused_editor;
    g_string_append_printf(calls, "[save %d]", tab != NULL ? (gint)(tab - world->tabs) : -1);
    if (tab != NULL && tab->buffer != NULL) gtk_text_buffer_set_modified(tab->buffer, FALSE);
    return TRUE;
}

/* The build (task_run_build_then(), Rust: the real one, never wrapped):
 * the project's .lookinfiles/tasks.toml runs /bin/true or /bin/false, or
 * there is none (no task: nothing else in the project makes one) */
static void write_tasks(void) {
    gchar* path = in_work("proj/.lookinfiles/tasks.toml");
    g_unlink(path);
    g_free(path);
    if (build_result == TASK_RUN_OK) put("proj/.lookinfiles/tasks.toml", "[[task]]\nname = \"build\"\nargs = [\"/bin/true\"]\n");
    if (build_result == TASK_RUN_FAILED) put("proj/.lookinfiles/tasks.toml", "[[task]]\nname = \"build\"\nargs = [\"/bin/false\"]\n");
}

/* --- The dialog --- */

static GtkWidget* find_dialog(GtkWidget* w) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, APP_TYPE_DIALOG) && gtk_widget_get_visible(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* d = find_dialog(c);
        if (d != NULL) return d;
    }
    return NULL;
}

/* Answer the dialog shown (polled while a step runs) */
static gboolean answer_dialog(gpointer data) {
    World* w = data;
    if (w->win == NULL) return G_SOURCE_REMOVE;
    GtkWidget* d = find_dialog(w->win);
    if (d == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = widget_dump(d);
    gchar* m = masked(dump);
    g_string_append_printf(w->dialogs, "dialog (answer %d):\n%s", w->answer, m);
    g_free(m);
    g_free(dump);
    GtkWidget* e1 = widget_dump_nth(d, GTK_TYPE_ENTRY, 0);
    GtkWidget* e2 = widget_dump_nth(d, GTK_TYPE_ENTRY, 1);
    gint answer = w->answer;
    w->answer = 4; /* then Cancel when it stays open */
    if (answer == 4 || e1 == NULL || e2 == NULL) {
        app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
        return G_SOURCE_CONTINUE;
    }
    static const gchar* const PROGRAMS[] = {"prog", "missing", "sub", "prog"};
    gtk_editable_set_text(GTK_EDITABLE(e1), PROGRAMS[answer]);
    gtk_editable_set_text(GTK_EDITABLE(e2), answer == 3 ? "a 'open" : "one \"two three\"");
    app_dialog_response(APP_DIALOG(d), APP_RESPONSE_OK);
    return G_SOURCE_CONTINUE;
}

/* --- Letting things settle --- */

static gchar* dap_state(void) {
    gchar* path = in_work("bin/dap.state");
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("none");
    g_free(path);
    return text;
}

/* Bytes written to the adapter it has not read yet (FIONREAD on its
 * standard input, through /proc): a loaded machine may not have run it */
static gint unread_requests(void) {
    gchar* path = in_work("bin/dap.pid");
    gchar* text = NULL;
    gint unread = 0;
    if (g_file_get_contents(path, &text, NULL, NULL)) {
        gchar* fd0 = g_strdup_printf("/proc/%s/fd/0", text);
        gint fd = open(fd0, O_RDONLY | O_NONBLOCK);
        if (fd >= 0) {
            if (ioctl(fd, FIONREAD, &unread) != 0) unread = 0;
            close(fd);
        }
        g_free(fd0);
        g_free(text);
    }
    g_free(path);
    return unread;
}

/* TRUE when the adapter of bin/dap.pid runs, a child of this side, its
 * answers all read (a new adapter starting on a loaded machine leaves the
 * state file of the one before, killed, as it was) */
static gboolean adapter_running(void) {
    gchar* path = in_work("bin/dap.pid");
    gchar* text = NULL;
    gboolean r = FALSE;
    if (g_file_get_contents(path, &text, NULL, NULL)) {
        gchar* stat_path = g_strdup_printf("/proc/%s/stat", text);
        gchar* st = NULL;
        if (g_file_get_contents(stat_path, &st, NULL, NULL)) {
            /* pid (comm) state ppid ... */
            const gchar* close_paren = strrchr(st, ')');
            gchar state = 0;
            gint ppid = 0;
            if (close_paren != NULL && sscanf(close_paren + 1, " %c %d", &state, &ppid) == 2) {
                r = state != 'Z' && state != 'X' && ppid == (gint)getpid();
            }
            g_free(st);
        }
        g_free(stat_path);
        if (r) {
            gchar* fd1 = g_strdup_printf("/proc/%s/fd/1", text);
            gint fd = open(fd1, O_RDONLY | O_NONBLOCK);
            gint unread = 0;
            if (fd >= 0) {
                if (ioctl(fd, FIONREAD, &unread) != 0) unread = 0;
                close(fd);
            }
            g_free(fd1);
            r = unread == 0;
        }
        g_free(text);
    }
    g_free(path);
    return r;
}

/* TRUE when the adapter's last request was a disconnect (the session then
 * waits for it to go, 2 s at most: a timer) */
static gboolean disconnecting(void) {
    gchar* path = in_work("bin/dap.log");
    gchar* text = NULL;
    gboolean r = FALSE;
    if (g_file_get_contents(path, &text, NULL, NULL)) {
        g_strchomp(text);
        const gchar* nl = strrchr(text, '\n');
        r = g_str_has_prefix(nl != NULL ? nl + 1 : text, "disconnect ");
    }
    g_free(text);
    g_free(path);
    return r;
}

/* Until the session ended or its adapter waits with nothing to read (not
 * told to go), the same (and the requests it got) for 700 ms */
static void settle(World* w, gint cap_ms) {
    gint64 end = g_get_monotonic_time() + (gint64)cap_ms * 1000;
    gint64 stable_since = g_get_monotonic_time();
    gchar* last = NULL;
    while (g_get_monotonic_time() < end) {
        for (gint i = 0; i < 50 && g_main_context_iteration(NULL, FALSE); i++) {
        }
        gchar* st = dap_state();
        gboolean active = CALL(debug_active)(w->app);
        gchar* log = in_work("bin/dap.log");
        GStatBuf sb;
        gint64 log_size = g_stat(log, &sb) == 0 ? (gint64)sb.st_size : -1;
        g_free(log);
        /* the notice too: a build waited for says so until it ends */
        const gchar* notice = app_notice_get(w->app, NULL, NULL);
        if (notice == NULL) notice = "";
        gboolean building = strcmp(notice, "Building before debugging…") == 0 || g_str_has_prefix(notice, "Running ");
        gchar* now = g_strdup_printf("%s %d %u %" G_GINT64_FORMAT " %s", st, active, (guint)calls->len, log_size, notice);
        /* exited: a new one may come (restart) */
        gboolean quiet = !building && (!active || (strcmp(st, "idle") == 0 && unread_requests() == 0 && !disconnecting()
                                       && adapter_running()));
        if (last == NULL || strcmp(last, now) != 0 || !quiet) stable_since = g_get_monotonic_time();
        g_free(last);
        last = now;
        g_free(st);
        if (g_get_monotonic_time() - stable_since > 700000) break;
        g_usleep(5000);
    }
    if (g_get_monotonic_time() >= end) fprintf(stderr, "settle: not quiet after %d ms (%s)\n", cap_ms, last);
    g_free(last);
    widget_dump_settle();
}

/* --- The state --- */

static void dump_console(GString* s, GtkTextBuffer* buf) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buf, &it);
    g_string_append(s, "console:");
    gint runs = 0;
    while (!gtk_text_iter_is_end(&it) && runs < 80) {
        GtkTextIter next = it;
        if (!gtk_text_iter_forward_to_tag_toggle(&next, NULL)) gtk_text_buffer_get_end_iter(buf, &next);
        GSList* tags = gtk_text_iter_get_tags(&it);
        g_string_append(s, " [");
        for (GSList* l = tags; l != NULL; l = l->next) {
            gchar* name = NULL;
            g_object_get(l->data, "name", &name, NULL);
            g_string_append_printf(s, "%s,", name);
            g_free(name);
        }
        g_slist_free(tags);
        gchar* text = gtk_text_iter_get_text(&it, &next);
        gchar* m = masked(text);
        g_string_append_printf(s, "] %s", m);
        g_free(m);
        g_free(text);
        it = next;
        runs++;
    }
    g_string_append_c(s, '\n');
}

static void dump_debug_page(GString* s, GtkWidget* page) {
    if (page == NULL) {
        g_string_append(s, "no debug page\n");
        return;
    }
    gchar* d = widget_dump(page);
    gchar* m = masked(d);
    g_string_append(s, m);
    g_free(m);
    g_free(d);
    GtkWidget* tv = widget_dump_nth(page, GTK_TYPE_TEXT_VIEW, 0);
    if (tv != NULL) dump_console(s, gtk_text_view_get_buffer(GTK_TEXT_VIEW(tv)));
    for (gint k = 0; k < 2; k++) {
        GtkWidget* list = widget_dump_nth(page, GTK_TYPE_LIST_VIEW, k);
        if (list == NULL) continue;
        GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        guint n = g_list_model_get_n_items(G_LIST_MODEL(sel));
        g_string_append_printf(s, "list %d: %u items, selected %u:", k, n,
                               gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(sel)));
        for (guint i = 0; i < n && i < 40; i++) {
            GObject* item = g_list_model_get_item(G_LIST_MODEL(sel), i);
            if (GTK_IS_STRING_OBJECT(item)) {
                g_string_append_printf(s, " [%s]", gtk_string_object_get_string(GTK_STRING_OBJECT(item)));
            } else if (GTK_IS_TREE_LIST_ROW(item)) {
                GtkTreeListRow* row = GTK_TREE_LIST_ROW(item);
                g_string_append_printf(s, " [d%u e%d x%d]", gtk_tree_list_row_get_depth(row),
                                       gtk_tree_list_row_get_expanded(row), gtk_tree_list_row_is_expandable(row));
            }
            g_object_unref(item);
        }
        g_string_append_c(s, '\n');
    }
}

static void dump_tab(GString* s, World* w, gint i) {
    EditorTab* t = &w->tabs[i];
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
    g_string_append_printf(s, "tab %d: %d lines, cursor %d, modified %d, current:", i,
                           gtk_text_buffer_get_line_count(t->buffer), gtk_text_iter_get_line(&it),
                           gtk_text_buffer_get_modified(t->buffer));
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(t->buffer), "debug-current-line");
    if (tag != NULL) {
        gchar* bg = NULL;
        g_object_get(tag, "paragraph-background", &bg, NULL);
        g_string_append_printf(s, " (tag %s)", bg);
        g_free(bg);
        gtk_text_buffer_get_start_iter(t->buffer, &it);
        while (gtk_text_iter_forward_to_tag_toggle(&it, tag)) {
            g_string_append_printf(s, " %d:%d", gtk_text_iter_get_line(&it), gtk_text_iter_get_line_offset(&it));
        }
    }
    g_string_append_c(s, '\n');
    GtkWidget* gutter = gtk_text_view_get_gutter(GTK_TEXT_VIEW(t->view), GTK_TEXT_WINDOW_LEFT);
    if (gutter != NULL) {
        gchar* r = widget_dump_render(gutter);
        gchar* sum = g_compute_checksum_for_string(G_CHECKSUM_SHA1, r, -1);
        g_string_append_printf(s, "  gutter %s\n", sum);
        g_free(sum);
        g_free(r);
    }
}

static gchar* new_log(World* w) {
    gchar* path = in_work("bin/dap.log");
    gchar* text = NULL;
    gsize len = 0;
    gchar* out;
    if (g_file_get_contents(path, &text, &len, NULL) && len >= w->log_seen) {
        out = masked(text + w->log_seen);
        w->log_seen = len;
    } else {
        out = g_strdup("");
    }
    g_free(text);
    g_free(path);
    return out;
}

/* GTK's debug message of each icon drawn: as many as frames */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

static gchar* state_of(World* w) {
    AppData* app = w->app;
    drop_frame_messages();
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "active %d\n", CALL(debug_active)(app));
    dump_debug_page(s, app->debug_page);
    for (gint i = 0; i < N_TABS; i++) {
        if (w->tabs[i].buffer != NULL) dump_tab(s, w, i);
    }
    const gchar* notice = app_notice_get(app, NULL, NULL);
    gchar* m = masked(notice);
    g_string_append_printf(s, "notice %s\n", m);
    g_free(m);
    g_string_append_printf(s, "build page %d\n", app->build_page != NULL);
    gchar* log = new_log(w);
    g_string_append_printf(s, "adapter:\n%s", log);
    g_free(log);
    g_string_append_printf(s, "%scalls %s\n", w->dialogs->str, calls->str);
    g_string_truncate(w->dialogs, 0);
    g_string_truncate(calls, 0);
    return g_string_free(s, FALSE);
}

/* --- The folders --- */

static void write_mode(void) {
    gchar* src = in_work("proj/main.c");
    gchar* missing = in_work("proj/nothere.c");
    gchar* json = g_strdup_printf(
        "{\"thread\": %d, \"text\": %d, \"stderr\": %d, \"line\": %d, \"init_fail\": %d, \"launch_fail\": %d, "
        "\"caps_done\": %d, \"bp_fail\": %d, \"config_fail\": %d, \"threads\": %d, \"stack\": %d, "
        "\"resume_fail\": %d, \"disconnect\": %d, \"src\": \"%s\", \"missing\": \"%s\"}",
        gtk_side_pick(4) != 0, gtk_side_pick(2), gtk_side_pick(3) == 0, 3 + gtk_side_pick(6),
        gtk_side_pick(10) == 0 ? 1 + gtk_side_pick(2) : 0, gtk_side_pick(10) == 0, gtk_side_pick(5) != 0,
        gtk_side_pick(10) == 0, gtk_side_pick(10) == 0, gtk_side_pick(5) != 0,
        gtk_side_pick(2) == 0 ? gtk_side_pick(5) : 0, gtk_side_pick(12) == 0,
        gtk_side_pick(6) == 0 ? 1 + gtk_side_pick(2) : 0, src, missing);
    put("bin/mode.json", json);
    g_free(json);
    g_free(src);
    g_free(missing);
}

static void write_script(const gchar* rel, gboolean on) {
    gchar* path = in_work(rel);
    if (on) {
        g_file_set_contents(path, FAKE_DAP_PY, -1, NULL);
        g_chmod(path, 0755);
    } else {
        g_unlink(path);
    }
    g_free(path);
}

/* rm -rf, again a moment later while an adapter of the last round still
 * writes its state there */
static void remove_tree(const gchar* path) {
    const gchar* argv[] = {"/bin/rm", "-rf", path, NULL};
    for (gint i = 0; i < 20; i++) {
        gint status = 0;
        if (g_spawn_sync(NULL, (gchar**)argv, NULL, G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, &status, NULL) &&
            status == 0) {
            return;
        }
        g_usleep(50000);
    }
}

static void rm_rf(const gchar* rel) {
    gchar* path = in_work(rel);
    remove_tree(path);
    g_free(path);
}

static gchar* lines(gint n, const gchar* fmt) {
    GString* s = g_string_new(NULL);
    for (gint i = 1; i <= n; i++) {
        g_string_append_printf(s, fmt, i);
        g_string_append_c(s, '\n');
    }
    return g_string_free(s, FALSE);
}

static void make_folders(void) {
    rm_rf("proj");
    rm_rf("bin");
    put("proj/.git/HEAD", "ref: refs/heads/main\n");
    gchar* c = lines(30, "int line%d;");
    put("proj/main.c", c);
    put("proj/util.c", c);
    g_free(c);
    gchar* py = lines(25, "x%d = 1");
    put("proj/app.py", py);
    put("proj/sub/other.py", py);
    g_free(py);
    put("proj/readme.txt", "read me\n");
    gchar* prog = in_work("proj/prog");
    g_file_set_contents(prog, "\177ELF\002\001\001", 7, NULL);
    g_chmod(prog, 0755);
    struct utimbuf t = {1000000, 1000000};
    utime(prog, &t);
    g_free(prog);
    /* The adapters found */
    gchar* bin = in_work("bin");
    g_mkdir_with_parents(bin, 0755);
    g_setenv("PATH", bin, TRUE);
    g_free(bin);
    gint native = gtk_side_pick(6); /* lldb-dap, both, gdb, none */
    write_script("bin/lldb-dap", native <= 1 || native >= 4);
    write_script("bin/gdb", native == 2 || native == 1);
    write_script("bin/python3", gtk_side_pick(6) != 0);
    put("bin/dap.state", "none");
    /* A virtual environment of the project, with debugpy or not */
    gint venv = gtk_side_pick(3);
    if (venv > 0) {
        put("proj/.venv/pyvenv.cfg", "home = /usr/bin\n");
        gchar* target = in_work("bin/python3");
        gchar* link = in_work("proj/.venv/bin/python3");
        put("proj/.venv/bin/.keep", "");
        if (symlink(target, link) != 0) g_printerr("no symlink\n");
        g_free(link);
        link = in_work("proj/.venv/bin/python"); /* the venv's Python found by its name */
        if (symlink(target, link) != 0) g_printerr("no symlink\n");
        g_free(target);
        g_free(link);
        if (venv == 2) put("proj/.venv/lib/python3.12/site-packages/debugpy/__init__.py", "");
    }
    write_mode();
}

static const gchar* some(const gchar* const* list, gint n) {
    return list[gtk_side_pick(n)];
}
#define SOME(list) some(list, G_N_ELEMENTS(list))

static void write_config(void) {
    gchar* ini = g_build_filename(cfg, "lookinfiles", "debug.ini", NULL);
    g_unlink(ini);
    if (gtk_side_pick(4) == 0) {
        g_free(ini);
        return; /* none */
    }
    DebugConfigStore* store = debug_config_store_new(ini);
    gchar* root = in_work("proj");
    DebugConfig* c = debug_config_store_get(store, root);
    static const gchar* const PROGRAMS[] = {"", "prog", "prog", "missing", "app.py", "sub/other.py", "sub"};
    static const gchar* const ARGS[] = {"", "", "-v 'two words'", "-v 'two words'", "x", "'open"};
    static const gchar* const CWDS[] = {"", "", "sub", "sub", "", "nope"};
    static const gchar* const ENVS[] = {"", "", "DBG_A=1 DBG_B='x y'", "DBG_A=1 DBG_B='x y'", "DBG_C=", "BAD"};
    static const gchar* const MODULES[] = {"", "", "", "pkg.main"};
    static const gchar* const PYTHONS[] = {"", "", "W/bin/python3", "W/proj/.venv/bin/python3", "", "W/bin/python3", "",
                                           "nopython"};
    g_free(c->program);
    c->program = g_strdup(SOME(PROGRAMS));
    g_free(c->args);
    c->args = g_strdup(SOME(ARGS));
    g_free(c->cwd);
    c->cwd = g_strdup(SOME(CWDS));
    g_free(c->env);
    c->env = g_strdup(SOME(ENVS));
    g_free(c->module);
    c->module = g_strdup(SOME(MODULES));
    const gchar* python = SOME(PYTHONS);
    g_free(c->python);
    c->python = g_str_has_prefix(python, "W/") ? g_build_filename(work, python + 2, NULL) : g_strdup(python);
    c->stop_on_entry = gtk_side_pick(2);
    c->build_first = gtk_side_pick(2);
    c->just_my_code = gtk_side_pick(2);
    debug_config_store_save(store, NULL);
    debug_config_store_free(store);
    g_free(root);
    g_free(ini);
}

static gchar* read_config(void) {
    gchar* ini = g_build_filename(cfg, "lookinfiles", "debug.ini", NULL);
    gchar* text = NULL;
    if (!g_file_get_contents(ini, &text, NULL, NULL)) text = g_strdup("(none)");
    gchar* m = masked(text);
    g_free(text);
    g_free(ini);
    return m;
}

/* --- The steps --- */

/* TASK_RUN_NO_TASK, OK, FAILED: a failure less often */
static gint pick_build(void) {
    static const gint R[] = {TASK_RUN_NO_TASK, TASK_RUN_OK, TASK_RUN_OK, TASK_RUN_NO_TASK, TASK_RUN_FAILED};
    return R[gtk_side_pick(5)];
}

static EditorTab* some_tab(World* w) {
    gint i = gtk_side_pick(N_TABS + 2);
    if (i >= N_TABS) i = gtk_side_pick(3); /* the sources more often */
    return gtk_side_pick(12) == 0 ? NULL : &w->tabs[i];
}

static void set_cursor(EditorTab* t, gint line) {
    if (t == NULL || t->buffer == NULL) return;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(t->buffer, &it, line);
    gtk_text_buffer_place_cursor(t->buffer, &it);
}

static GtkGesture* gesture_of(GtkWidget* w, guint button) {
    GListModel* ctls = gtk_widget_observe_controllers(w);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctls) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_GESTURE_CLICK(c) && (button == 0 || gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)) {
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(ctls);
    return found;
}

static GtkWidget* gesture_widget(GtkWidget* w) {
    if (gesture_of(w, 0) != NULL) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = gesture_widget(c);
        if (found != NULL) return found;
    }
    return NULL;
}

static const guint KEYS[] = {GDK_KEY_F5, GDK_KEY_F5, GDK_KEY_F5, GDK_KEY_F6, GDK_KEY_F9, GDK_KEY_F10, GDK_KEY_F11, GDK_KEY_F11, GDK_KEY_F4};
static const GdkModifierType MODS[] = {0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_CONTROL_MASK | GDK_SHIFT_MASK, GDK_ALT_MASK, GDK_SUPER_MASK};

static void step(World* w, gint what, GString* s) {
    AppData* app = w->app;
    GtkWidget* page = app->debug_page;
    switch (what) {
    case 0:
    case 1: { /* F9 on a line */
        EditorTab* t = some_tab(w);
        gint line = gtk_side_pick(32);
        g_string_append_printf(s, "toggle tab %d line %d", t != NULL ? (gint)(t - w->tabs) : -1, line);
        set_cursor(t, line);
        if (gtk_side_pick(2) == 0) CALL(debug_toggle_breakpoint)(app, t);
        else g_string_append_printf(s, " taken %d", CALL(debug_handle_key)(app, t, GDK_KEY_F9, 0));
        break;
    }
    case 2: { /* a click in the mark column */
        gint i = gtk_side_pick(4);
        EditorTab* t = &w->tabs[i];
        gint line = gtk_side_pick(20);
        g_string_append_printf(s, "gutter click tab %d line %d", i, line);
        GtkWidget* gutter = gtk_text_view_get_gutter(GTK_TEXT_VIEW(t->view), GTK_TEXT_WINDOW_LEFT);
        GtkWidget* gw = gutter != NULL ? gesture_widget(gutter) : NULL;
        GtkGesture* g = gw != NULL ? gesture_of(gw, 0) : NULL;
        if (g != NULL) {
            GtkTextIter it;
            gint y = 0, height = 0, wx = 0, wy = 0;
            gtk_text_buffer_get_iter_at_line(t->buffer, &it, line);
            gtk_text_view_get_line_yrange(GTK_TEXT_VIEW(t->view), &it, &y, &height);
            gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(t->view), GTK_TEXT_WINDOW_LEFT, 0, y + height / 2, &wx, &wy);
            g_signal_emit_by_name(g, "pressed", 1, 2.0, (gdouble)wy);
        } else {
            g_string_append(s, " (no gesture)");
        }
        break;
    }
    case 3: { /* lines inserted or deleted */
        gint i = gtk_side_pick(4);
        EditorTab* t = &w->tabs[i];
        GtkTextIter a, b;
        gint line = gtk_side_pick(12);
        gtk_text_buffer_get_iter_at_line(t->buffer, &a, line);
        if (gtk_side_pick(2) == 0) {
            g_string_append_printf(s, "insert tab %d line %d", i, line);
            gtk_text_buffer_insert(t->buffer, &a, "new\nnew\n", -1);
        } else {
            gtk_text_buffer_get_iter_at_line(t->buffer, &b, line + 1 + gtk_side_pick(3));
            g_string_append_printf(s, "delete tab %d line %d", i, line);
            gtk_text_buffer_delete(t->buffer, &a, &b);
        }
        break;
    }
    case 4:
    case 5:
    case 6:
    case 7: { /* a key */
        guint key = what <= 5 && gtk_side_pick(2) == 0 ? GDK_KEY_F5 : KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
        GdkModifierType mods = gtk_side_pick(2) == 0 ? 0 : MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
        EditorTab* t = some_tab(w);
        w->answer = gtk_side_pick(5);
        if (t != NULL) app->last_focused_editor = t;
        g_string_append_printf(s, "key %x mods %x tab %d answer %d", key, mods, t != NULL ? (gint)(t - w->tabs) : -1,
                               w->answer);
        g_string_append_printf(s, " taken %d", CALL(debug_handle_key)(app, t, key, mods));
        break;
    }
    case 8: { /* a button of the Debug tab */
        gint b = gtk_side_pick(8);
        GtkWidget* btn = page != NULL ? widget_dump_nth(page, GTK_TYPE_BUTTON, b) : NULL;
        g_string_append_printf(s, "button %d", b);
        if (btn != NULL && gtk_widget_is_sensitive(btn)) g_signal_emit_by_name(btn, "clicked");
        break;
    }
    case 9: { /* a frame chosen */
        guint pos = (guint)gtk_side_pick(4);
        g_string_append_printf(s, "select frame %u", pos);
        GtkWidget* list = page != NULL ? widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 0) : NULL;
        if (list != NULL) {
            GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(list));
            if (pos < g_list_model_get_n_items(G_LIST_MODEL(sel))) gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), pos);
        }
        break;
    }
    case 10: { /* a variable unfolded or folded */
        guint pos = (guint)gtk_side_pick(8);
        g_string_append_printf(s, "unfold %u", pos);
        GtkWidget* list = page != NULL ? widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 1) : NULL;
        if (list != NULL) {
            GListModel* m = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
            if (pos < g_list_model_get_n_items(m)) {
                GtkTreeListRow* row = g_list_model_get_item(m, pos);
                gtk_tree_list_row_set_expanded(row, !gtk_tree_list_row_get_expanded(row));
                g_object_unref(row);
            }
        }
        break;
    }
    case 11: { /* an expression */
        static const gchar* const EXPR[] = {"x + 1", "fail", "a <b>", ""};
        const gchar* e = GTK_SIDE_SOME(EXPR);
        g_string_append_printf(s, "evaluate [%s]", e);
        GtkWidget* entry = NULL;
        for (gint k = 0; page != NULL && entry == NULL && widget_dump_nth(page, GTK_TYPE_ENTRY, k) != NULL; k++) {
            GtkWidget* en = widget_dump_nth(page, GTK_TYPE_ENTRY, k);
            if (gtk_widget_has_css_class(en, "debug-eval")) entry = en;
        }
        if (entry != NULL) {
            gtk_editable_set_text(GTK_EDITABLE(entry), e);
            g_signal_emit_by_name(entry, "activate");
        }
        break;
    }
    case 12:
        g_string_append(s, "stop");
        CALL(debug_stop)(app);
        break;
    case 13:
        g_string_append(s, "adapter's ways changed");
        write_mode();
        break;
    case 14:
        build_result = pick_build();
        write_tasks();
        g_string_append_printf(s, "build result %d", build_result);
        break;
    case 15: { /* a tab modified */
        gint i = gtk_side_pick(4);
        g_string_append_printf(s, "modified %d", i);
        gtk_text_buffer_set_modified(w->tabs[i].buffer, TRUE);
        app->last_focused_editor = &w->tabs[gtk_side_pick(2) == 0 ? i : gtk_side_pick(4)];
        break;
    }
    case 19: { /* a tab closed and opened again: a new buffer of its file */
        gint i = gtk_side_pick(4);
        EditorTab* t = &w->tabs[i];
        g_string_append_printf(s, "reopened %d", i);
        GtkTextBuffer* old = t->buffer;
        t->buffer = gtk_text_buffer_new(NULL);
        gchar* text = NULL;
        if (t->path != NULL && g_file_get_contents(t->path, &text, NULL, NULL)) gtk_text_buffer_set_text(t->buffer, text, -1);
        else gtk_text_buffer_set_text(t->buffer, "a\nb\nc\n", -1);
        g_free(text);
        gtk_text_buffer_set_modified(t->buffer, FALSE);
        gtk_text_view_set_buffer(GTK_TEXT_VIEW(t->view), t->buffer);
        g_object_unref(old);
        break;
    }
    case 16: /* start or continue, choose: direct */
    default: {
        EditorTab* t = some_tab(w);
        gboolean choose = gtk_side_pick(4) == 0;
        w->answer = gtk_side_pick(5);
        g_string_append_printf(s, "%s tab %d answer %d", choose ? "choose" : "start", t != NULL ? (gint)(t - w->tabs) : -1,
                               w->answer);
        if (choose) CALL(debug_choose_and_start)(app, t);
        else CALL(debug_start_or_continue)(app, t);
        break;
    }
    }
}

static GtkWidget* tab_view(World* w, gint i) {
    EditorTab* t = &w->tabs[i];
    t->buffer = gtk_text_buffer_new(NULL);
    gchar* text = NULL;
    if (t->path != NULL && g_file_get_contents(t->path, &text, NULL, NULL)) gtk_text_buffer_set_text(t->buffer, text, -1);
    else gtk_text_buffer_set_text(t->buffer, "a\nb\nc\n", -1);
    g_free(text);
    gtk_text_buffer_set_modified(t->buffer, FALSE);
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    t->app = w->app;
    diff_gutter_attach(t->view, TRUE);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_size_request(scroll, 150, 520);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), t->view);
    return scroll;
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        world = &w;
        w.dialogs = g_string_new(NULL);
        make_folders();
        write_config();
        build_result = pick_build();
        write_tasks();
        AppData* app = g_new0(AppData, 1);
        w.app = app;
        app->base_dir = in_work("proj"); /* the project F7 builds when no tab has the focus */
        app->num_workspaces = 1;
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1200, 900);
        app->window = GTK_WINDOW(w.win);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_size_request(app->notebook, 400, -1);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
        gtk_box_append(GTK_BOX(box), app->notebook);
        for (gint i = 0; i < N_TABS; i++) {
            w.tabs[i].path = TAB_PATHS[i] != NULL ? in_work(TAB_PATHS[i]) : NULL;
            GtkWidget* v = tab_view(&w, i);
            if (i < 4) gtk_box_append(GTK_BOX(box), v);
            else g_object_ref_sink(v);
            app->editors = g_list_append(app->editors, &w.tabs[i]);
        }
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(box));
        gtk_window_present(GTK_WINDOW(w.win));
        CALL(debug_init)(app);
        CALL(debug_init)(app); /* once */
        guint answering = g_timeout_add(20, answer_dialog, &w);
        gtk_side_settle(w.win);
        gchar* st = state_of(&w);
        gchar* label = g_strdup_printf("round %u start", round);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            /* Sessions started more often; while one runs, its keys and
             * the Debug tab more often */
            static const gint IDLE[] = {16, 17, 18, 4, 4, 0};
            static const gint ACTIVE[] = {4, 5, 6, 7, 7, 7, 8, 8, 9, 10, 10, 11, 11, 12, 0};
            gint what = gtk_side_pick(32);
            if (what >= 20) {
                what = CALL(debug_active)(app) ? ACTIVE[gtk_side_pick(G_N_ELEMENTS(ACTIVE))]
                                               : IDLE[gtk_side_pick(G_N_ELEMENTS(IDLE))];
            }
            GString* s = g_string_new(NULL);
            g_string_append_printf(s, "step %d: ", what);
            step(&w, what, s);
            settle(&w, 20000); /* a loaded machine may take seconds to start an adapter */
            g_string_append_c(s, '\n');
            gchar* now = state_of(&w);
            g_string_append(s, now);
            g_free(now);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        CALL(debug_free)(app);
        CALL(debug_free)(app); /* nothing left */
        task_run_free(app);
        settle(&w, 1500);
        g_source_remove(answering);
        gchar* ini = read_config();
        gchar* log = new_log(&w);
        drop_frame_messages();
        st = g_strdup_printf("debug.ini:\n%s\nadapter:\n%scalls %s\n", ini, log, calls->str);
        g_string_truncate(calls, 0);
        label = g_strdup_printf("round %u end", round);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        g_free(ini);
        g_free(log);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        w.win = NULL;
        world = NULL;
        for (gint i = 0; i < N_TABS; i++) {
            g_free(w.tabs[i].path);
            g_clear_object(&w.tabs[i].buffer);
        }
        g_list_free(app->editors);
        app->editors = NULL;
        g_string_free(w.dialogs, TRUE);
        /* app kept: idles of the session may still point to it */
    }
}

int main(int argc, char** argv) {
    /* The configuration folder of this process (GLib reads it once) */
    cfg = g_dir_make_tmp("dbgcfg-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", cfg, TRUE);
    const gchar* dir = g_getenv("DIFF_DIR");
    const gchar* side = g_getenv("DIFF_SIDE");
    work = g_strdup_printf("%s/w%s-%d", dir != NULL ? dir : g_get_tmp_dir(), side != NULL ? side : "x", (gint)getpid());
    g_mkdir_with_parents(work, 0755);
    gchar* canon = realpath(work, NULL);
    if (canon != NULL) {
        g_free(work);
        work = g_strdup(canon);
        free(canon);
    }
    int rc = gtk_side_main(argc, argv, "debug_session", run);
    remove_tree(work);
    remove_tree(cfg);
    return rc;
}
