# Plan: one SSH connection per machine on Windows (libssh)

Status: **done** (steps 1 to 4 tested on Windows, steps 5 and 6 done). Files, previews, Git tab,
System Monitor, notebook kernels, language servers and terminals all run
over one shared libssh connection per machine (one password, no `ssh.exe`;
terminals checked for colours, full-screen programs, typed accents,
resizing and Ctrl+C). Kernels, language servers and terminals go through
the loopback relay over the link (terminals with the `-mconsole`
`lookinfiles-relay.exe`).

### Where things are (read before step 4)

| Module                | What it does                                                      |
| --------------------- | ----------------------------------------------------------------- |
| `core/ssh_target.h`   | `SshTarget` (header only)                                         |
| `core/ssh_link`       | the connection, its thread, auth, keep-alive, registry, channels  |
| `core/ssh_channel`    | a channel as a `GIOStream` + stderr + exit status                 |
| `core/ssh_watch`      | the socket poll source (Unix `GPollFD`, Windows `WSAPoll` thread) |
| `core/ssh_trace`      | debug log to the file named by `LOOKINFILES_SSH_LOG`              |
| `core/ssh_link_exec`  | `ssh_link_exec()`: a command's stdout, stderr, status             |
| `core/ssh_process`    | `SshProcess`: a streamed command, `GSubprocess` or channel        |
| `core/ssh_relay`      | loopback TCP relay server + single-use ticket registry (Rust)     |
| `core/ssh_relay_helper` | `--ssh-channel` helper process (stdio <-> framed relay socket)  |
| `core/ssh_relay_main` | `-mconsole` entry point for Windows `lookinfiles-relay.exe`       |
| `core/ssh_session`    | dispatch: link or `ssh` program (`ssh_exec_*`, `ssh_spawn`, argv) |
| `core/sftp_client`    | `Sftp`: an SFTP session on an `sftp` subsystem channel of the link (`ssh_open_sftp()`) |
| `explorer/remote_session` | opens / closes the link, its prompts (`on_link_ask()`)        |

- **Switch**: `ssh_link_enabled()`: on by default on Windows, off on Linux;
  the Preferences (**Remote machines**, read at launch) change the default,
  and `LOOKINFILES_SSH_LIBSSH=1` (or `0`) wins over both. To try the libssh path on
  Linux, run with `LOOKINFILES_SSH_LIBSSH=1`.
- **No link, no login**: when libssh is in use and the machine has no open
  link, the commands fail at once with `G_IO_ERROR_NOT_CONNECTED` and the
  application is told (`report_missing()` in `ssh_session`, in Rust:
  `rust/lookin/src/core/ssh_session.rs`); they never start an `ssh`
  program that would log in by itself.
- **Size**: the link and the channel are in Rust, each near the 1 200-line
  limit of `AGENTS.md` per file: `rust/lookin/src/core/ssh_link.rs` (with
  `ssh_link_auth.rs`, connecting and authenticating, and
  `ssh_link_open.rs`, opening channels) and `ssh_channel.rs` (with
  `ssh_channel_types.rs`, its GObject types, glib-rs subclasses); built with
  the `have_libssh` cfg. Put new code in new modules (`ssh_relay`...); if a
  change to them is needed, split them first, in a commit of its own that
  changes no behaviour.

### Lessons from the Windows tests (keep them)

- **Trace.** `LOOKINFILES_SSH_LOG=ssh.log ./lookinfiles.exe` writes the
  link's states and libssh's messages (identical lines collapsed, socket
  events sampled). New code on the link path logs its states and return
  codes with `ssh_trace()`, **never** a secret, a ticket or file data. Ask
  the user for `head -100 ssh.log`, not the whole file.
- **Local paths on Windows** have `\` separators (`g_build_filename()`):
  compare paths with the mounts as `vfs.rs` does (`local_key()`) and
  `remote_path.rs` (`sep_key()`), and send the server `/` only. A path
  that does not match its mount looks local: a notebook then ran a local
  Python (console windows) instead of the remote kernel.
- **Failures must be visible.** A remote program that stops says why in
  the UI, not only in the log: the notebook keeps the end of the bridge's
  stderr (`ipynb_kernel.rs`), the status bar says "(not running)" for a
  language server, and `code_intel.rs` traces why a remote one did not
  start (`lsp:` lines). Do the same for the terminal.
- **"Main thread"** is tested with
  `g_main_context_is_owner(g_main_context_default())`, true only while the
  main loop runs. A unit test that checks a main-thread rule must
  `g_main_context_acquire(NULL)` first (see `test_spawn_over_link`).
- **Main-thread waits.** The main thread may wait for a channel (the link
  is already authenticated, it is quick: `vfs` `no_login`, `ssh_link_exec()`
  joins a worker); it must never wait for a login.
- **Each step**: the user tests it on Windows (MSYS2 UCRT64, libssh 0.12)
  before the next; what only runs on Windows is at least compiled with
  MinGW (`-fsyntax-only`) before it is handed over.

## The problem

On Linux every remote command goes through one OpenSSH master connection
per machine (`ControlMaster`, `core/ssh_session`): the password is asked
once. The Windows OpenSSH client (`ssh.exe`) has no multiplexing, so every
SFTP session and every remote command is a connection of its own, and each
one may ask for the password again:

| Who                                         | How it reaches the machine                 |
| ------------------------------------------- | ------------------------------------------ |
| files (`core/vfs`)                          | `Sftp::open()`: `ssh -s host sftp`         |
| System Monitor (every second), Diagnostics  | `ssh_exec_async()`                         |
| Git badges / branch (`git_remote`), Changes | `ssh_exec_async()`, `vfs_exec_output()`           |
| search, Go to File, Deep Search, Disk Usage | `vfs_exec_output()`, `vfs_spawn_process()`                |
| Git tab copy (`git_mirror`)                 | `vfs_spawn_process()`                              |
| language servers (`code_intel`)             | `vfs_command_words()` (a local process)     |
| Jupyter kernels (`ipynb_run`)               | `ssh_session_argv()` (a local process)     |
| terminal (`terminal.rs`)                     | `ssh_session_argv(SSH_ARGV_TTY \| NO_MUX)` |

Besides the prompts, a full SSH handshake each second (System Monitor) is
slow, fills the server's logs and may get the address banned (fail2ban).

Today's workaround: a key with ssh-agent (no prompt at all). This plan is
the real fix: the application owns the connection and opens SSH channels
on it, as the OpenSSH master does.

## Decision to revisit

The remote work chose "OpenSSH `ssh` binary + in-house SFTP, no libssh".
This plan adds libssh (LGPL, in MSYS2 as `mingw-w64-x86_64-libssh`, in
Debian/Ubuntu as `libssh-dev`) as an **optional** dependency
(`HAVE_LIBSSH`, like VTE or poppler). Without it, nothing changes.

Rejected alternative: a single `ssh.exe` carrying our own multiplexing
protocol. It needs a demultiplexing program on the machine (Python, Perl,
or an uploaded binary per architecture): fragile, and it rebuilds what SSH
channels already do.

## Design

One `SshLink` per machine: a libssh session, authenticated once, living on
a thread of its own with its own `GMainContext` (as `core/vfs` does). Every
user of the machine opens **channels** on it. libssh is non-blocking on
that thread (`ssh_set_blocking(session, 0)` + a poll source on its socket):
a slow reader never blocks the others nor the UI thread.

Lesson of the terminal freeze (Linux, 2026-11): remote terminals went
through the OpenSSH master; when one terminal stopped reading, the master
wrote to it with blocking writes and every other user of the machine froze
with it, the application included (ssh had to be killed with `kill -9`).
Since then terminals use `SSH_ARGV_NO_MUX`. Pipes (exec, sftp) are fine.
The link must never repeat this: one channel's full buffer stops reading
*that* channel only, and no write of the link thread ever blocks.

### New modules (layer 1, `core/`, GIO + libssh, no widgets, unit-tested)

- **`core/ssh_link`**: connect, authenticate, keep alive, close.
  - Options from `~/.ssh/config` (`ssh_options_parse_config()`), then the
    machine's own settings (host, user, port, identity file) over them.
  - Host key: checked against `~/.ssh/known_hosts`
    (`ssh_session_is_known_server()`); an unknown key is shown with its
    SHA-256 fingerprint through the existing confirmation prompt (same
    behaviour as `StrictHostKeyChecking=accept-new` today: a new host is
    added after a "yes", a **changed** key is refused with ssh's message).
  - Authentication order: agent, public keys (passphrase asked through the
    prompt), keyboard-interactive (each question through the prompt), then
    password. The prompts reuse the `SshAskpassFunc` dialogs of
    `remote_session.rs` (`on_ask()`), called on the main thread through a
    small async request; the link thread waits for the answer, never the
    UI thread. Secrets are wiped after use and never kept: once
    authenticated, the session needs none.
  - Keep-alive every 15 s, 3 missed = lost (as `ServerAliveInterval=15`,
    `ServerAliveCountMax=3`). On loss: every channel fails with
    `G_IO_ERROR_CONNECTION_CLOSED`; reconnecting asks again (once, not in
    a loop: same rule as `ssh_session_on_master_missing()`).
- **`core/ssh_channel`**: a channel as a `GIOStream` (input = stdout,
  output = stdin), plus its stderr as a `GInputStream` and its exit status.
  Kinds: `exec` (a command line), `subsystem` (`sftp`), `shell` with a pty
  (size, resize). Reads and writes are queued to the link thread; the
  stream methods are the async ones (sync versions only for worker
  threads, as `vfs` calls).

### Wiring (step by step, each a commit that builds and passes)

1. **Link + SFTP** (done). `Sftp::open()` gets a libssh path: when the
   machine has an `SshLink`, open a `subsystem sftp` channel and call
   `Sftp::new(input, output)` on its streams (the client already takes any
   pair of streams; nothing else in `vfs` changes). `remote_session_connect()`
   opens the link instead of `SshMaster::start()` when libssh is in use.
   Result: browsing, previews, save: one password.
2. **Remote commands** (done). `ssh_exec_sync()` / `ssh_exec_async()` /
   `ssh_spawn()` open an `exec` channel. `ssh_spawn()` returned a
   `GSubprocess`: changed it (and `vfs_spawn_process()`) to return a small
   `SshProcess` interface (stdout stream, stdin stream, wait/exit status,
   force-exit) implemented both by a `GSubprocess` and by a channel; the
   few callers (`git_mirror`, `deep_search`, `disk_scan`) adapt.
   Result: System Monitor, Git badges, search, Disk Usage: no more prompts,
   and a channel opens in milliseconds instead of a handshake.
3. **Programs that want a command line** (done and tested on Windows;
   kernels, language servers):
   they start a local process from `ssh_session_argv()` /
   `vfs_command_words()`. Give them a relay instead of `ssh.exe`:
   `lookinfiles --ssh-channel <port> <id> <command>`, which copies its
   stdin/stdout/stderr to an `exec` channel the instance opens for that
   command and exits with the channel's status. The callers do not change:
   `ssh_session_argv()` returns the relay's argv when the link is in use.
   Protocol: see "Relay protocol" below.
4. **Terminal** (done and tested on Windows). The same relay with
   a pty channel (the ticket says so).
   `terminal.rs` asks `SSH_ARGV_TTY | SSH_ARGV_NO_MUX`: with a link,
   `NO_MUX` no longer means "a connection of its own" but "never through
   the OpenSSH master"; the freeze lesson is kept by the relay's flow
   control (a terminal not read stops its own channel only). Failed remote
   terminals (spawn error or exit 255) stay open with a status-bar notice
   and `[ Press Enter to close ]` so the error text remains visible.
   Windows relay details implemented here:
   - *Console-subsystem helper.* `lookinfiles.exe` is linked `-mwindows`,
     so Windows does not attach it to ConPTY (`terminal/vt_pty.rs`).
     `Makefile` builds a small `-mconsole` helper `lookinfiles-relay.exe`
     (`core/ssh_relay_main.c` + `ssh_relay_helper.o` + `app_paths.o` +
     `ssh_trace.o`, bundled by `build_windows_zip.sh`, listed in
     `docs/packaging.md`). `ssh_relay_argv()` selects
     `lookinfiles-relay.exe` when `tty` is true and keeps `lookinfiles.exe`
     for non-tty relays (so kernels and language servers never flash a
     console window).
   - *Console settings in tty mode* (`ssh_relay_helper_windows.rs`): stdin, stdout
     and stderr are switched to `_O_BINARY`; in tty mode input sets
     `ENABLE_VIRTUAL_TERMINAL_INPUT` (clearing line input, echo and
     processed input), output sets `ENABLE_PROCESSED_OUTPUT |
     ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN`,
     both console code pages are set to `CP_UTF8`, `Ctrl+C` is ignored
     locally so `0x03` reaches the remote shell, and all settings are
     saved and restored on exit. Output writes use `WriteFile()` via
     `std_handle()`; a console is read with `ReadConsoleW()` and converted
     to UTF-8 (`ReadFile()` in the UTF-8 code page gives NUL bytes for
     non-ASCII keys on many Windows versions), and 0-byte console reads do
     not send EOF.
5. **Switch.** Done: on Windows the link is used when built with libssh,
   Linux keeps the OpenSSH master, `LOOKINFILES_SSH_LIBSSH` selects either
   (`ssh_link_enabled()`); `ssh_session_shares_connection()` (master or
   link) gates `connect_files()` and the `no_login` guard of `vfs.rs`, the
   fallback for builds without libssh. The Preferences, **Remote
   machines** page, choose the transport (`[Remote] ssh=auto|libssh|openssh`
   in `settings.ini`, applied by `preferences_apply_ssh()` at startup
   through `ssh_link_set_enabled()`; the variable still wins). Read at
   launch only: machines connected with one transport cannot move to the
   other.
6. **Diagnostics and docs** (done). The Diagnostics tab shows which
   transport a machine uses (`Connection` section + header) and lists
   `libssh` under `Built In`; `docs/packaging.md` lists the libssh DLLs
   (`libssh.dll`, `libcrypto-3-x64.dll`, `zlib1.dll`) for the Windows
   bundle; `make deps` (`tools/check_deps.sh`) lists libssh as optional;
   user guide `remote.md` and `diagnostics.md` updated (with their French
   l10n pages).

### Implementation decisions

Settled here so that every step is written the same way.

- **Modules and layers.** `SshTarget` is in the header-only
  `core/ssh_target.h`. Rules in `tools/check_deps.py` (now):
  `ssh_channel:i18n`, `ssh_link:ssh_target,ssh_channel,ssh_watch,ssh_trace,i18n`,
  `ssh_link_exec:ssh_link,ssh_channel,i18n`,
  `ssh_relay:ssh_target,ssh_link,ssh_channel,ssh_trace,app_paths,i18n`,
  `ssh_relay_helper:ssh_relay,app_paths`, `ssh_process:ssh_channel`,
  `ssh_session:...,ssh_link,ssh_channel,ssh_link_exec,ssh_process,ssh_relay`. A new
  module gets its rule there and its objects in `LIBSSH_SRCS` /
  `LIBSSH_OBJS` of the Makefile when it needs libssh. `ssh_link` never includes
  `ssh_session` nor `ssh_askpass` (both would make a cycle): the dispatch
  "link or `ssh` program" lives in `ssh_session` (`ssh_open_sftp()` for SFTP).
- **Finding a machine's link.** A registry inside `ssh_link`:
  `ssh_link_lookup(const SshTarget*)` returns a new ref or NULL, keyed by
  `user@host:port` (empty user and port 0/22 normalised), guarded by a
  `GMutex` (the `vfs` thread looks it up). `remote_session` creates the link
  on connect, holds the owning ref and closes it on disconnect; a closed
  link leaves the registry at once.
- **Prompts.** `ssh_link` has its own callback,
  `SshLinkAskFunc(SshLinkAsk* ask, SshLinkAskKind kind, const gchar* prompt,
  gpointer data)`, answered once with `ssh_link_reply(ask, answer)`
  (secret, yes/no, notice: the same three kinds as `SshAskpassKind`, not
  the same type). It is always called on the main thread
  (`g_main_context_invoke()` on the default context). In `remote_session.rs`
  the dialog body of `on_ask()` becomes a static helper taking a reply
  callback, shared by `on_ask()` and the new `on_link_ask()`.
- **`SshProcess`** (done, `core/ssh_process`). Behind `Process`: `stdin()`,
  `stdout()`, `force_exit()`, `wait()` (the exit status, -1 unknown),
  `stopper()` (stops it from another thread) and stopped when dropped, wrapping a `GSubprocess` or a channel
  (whose stderr a thread reads and drops). Worker threads only:
  `ssh_spawn()` refuses the main thread.
- **Threads.** Every libssh call runs on the link thread, none elsewhere
  (a libssh session is not thread-safe). Channel streams are `GIOStream`
  subclasses whose async methods post the request to the link thread and
  complete in the caller's thread-default context (the `vfs` thread for
  SFTP); the sync methods wait on a `GCond` and are refused on the main
  thread (`g_return_val_if_fail`).
- **Socket polling.** `core/ssh_watch` (`ssh_watch_new()`), a
  level-triggered source that never closes the socket. Not
  `g_socket_create_source()`: on Windows a `GSocket` remembers an event
  until its own I/O clears it, and libssh reads the socket itself, so the
  source stayed ready for ever (one core at 100 %, the connection never
  progressing; seen on the user's machine). Unix: a plain `GPollFD`.
  Windows: a thread waits in `WSAPoll()` and wakes the loop; never
  `WSAEventSelect()`, which forces the socket non-blocking: libssh switches
  it back to blocking once the TCP connection is made, that fails, and the
  session stays "connecting" until the timeout (seen on the user's machine).
  Ask for "writable" only when libssh has bytes to send or the TCP
  connection is still being made: a connected socket is always writable.
- **Keep-alive.** A 15 s timeout on the link context calls
  `ssh_send_keepalive()`; a missing reply counts as a miss, 3 misses = lost
  (libssh has no keep-alive of its own).
- **Build.** The Makefile detects `pkg-config --exists libssh` like
  `HAVE_POPPLER` and defines `HAVE_LIBSSH`. Without it the link and
  the channel (`have_libssh` in the Rust) are not built, the dispatch code is under `#ifdef`, and
  the ssh_link / ssh_channel / ssh_relay suites run no case (the test server
  needs `libssh/server.h`, part of `libssh-dev` and the MSYS2 package).

### Relay protocol (steps 3 and 4)

- **Module.** `core/ssh_relay` + `core/ssh_relay_helper` (layer 1, sharing
  `core/ssh_relay.h` to stay under the 1 200-line limit): the server in the
  instance, in Rust (`rust/lookin/src/core/ssh_relay.rs`: tickets, command
  lines, the relay thread; `ssh_relay_conn.rs`: one connection), and the
  helper, in C. Rules:
  `ssh_relay:ssh_target,ssh_link,ssh_channel,ssh_trace,app_paths,i18n`,
  `ssh_relay_helper:ssh_relay,app_paths`;
  `ssh_session` includes `ssh_relay` (for the argv), never the opposite.
  `lookin_main()` (`app/main_app.rs`) checks `ssh_relay_is_helper(argc, argv)` before any GTK call and
  returns `ssh_relay_helper_main(argc, argv)`, as it does for askpass. The
  program path is the one given to `ssh_askpass_serve()`.
- **Ticket in a private file, never on the command line.** Language
  servers (`lsp_client.rs`) and kernels (`ipynb_kernel.rs`) build their own
  `GSubprocessLauncher`, and the terminal spawns through VTE/ConPTY: a
  variable set with `ssh_session_set_env()` would not reach the relay. And
  a command line is readable by other local users (`/proc/*/cmdline` on
  Linux): no secret may go there. So every call of `ssh_session_argv()`
  that goes through a link registers a **ticket** in the instance:
  - 128 random bits (hex), bound to the link and the tty flag; **single
    use**; dropped after 60 s if unused.
  - Written to `app_runtime_dir()/relay/<id>` (the directory `0700`, the
    file created `0600` with `O_CREAT | O_EXCL`; on Windows the directory
    is under the user's profile). `<id>` is a counter, not a secret.
  - The argv is `<program> --ssh-channel <port> <id>`, and the callers
    append the remote command after it, as they do after `ssh ... host`
    today (`ipynb_run`, `vfs_command_words()`, `terminal.rs`: the command is
    not known when `ssh_session_argv()` runs). The relay takes its
    arguments after `<id>` as that command (none: a login shell), reads
    the file, **deletes it at once**, then sends the ticket and the
    command. The instance also
    deletes the file when the ticket is used or expires, and every
    remaining one at exit.
  - No private runtime directory (`app_runtime_dir()` returns NULL): no
    relay, the machine uses the `ssh` program.
  - Libssh in use but **no open link**: `ssh_session_argv()` reports the
    machine missing and returns the `ssh` argv with `BatchMode=yes`, so
    that a kernel or language server restarted in a loop fails at once
    instead of asking for a password each time.
  - Windows: `g_open()` ignores the mode; the directory under the user's
    profile is private by its ACL, which is enough.
  Whoever can read the ticket file is the user (`0600`, private
  directory), who may run any command on the machine anyway; another user
  sees only the id and the command, which open nothing. Callers that
  run the same argv twice must call `ssh_session_argv()` again (check
  `ipynb_run` and `code_intel` rebuild it at each start).
- **Server.** `ssh_relay_serve()` listens on `127.0.0.1`, port 0 (chosen
  by the system), started with the first link, stopped with the last. It
  runs on a thread of its own with its own `GMainContext` (as `vfs`), not
  in the link's: the channels' async calls complete in that context.
  Accepting, reading and writing are async, and no write ever blocks.
- **Handshake.** The relay connects and sends four text lines:
  `LOOKIN-RELAY 1`, the ticket, `<rows> <cols>` (the size of its
  terminal, `0 0` without a tty), then the command (`g_strescape()`d as in
  `ssh_askpass.rs`, since `ipynb_run.rs` passes the multi-line
  `ipynb_bridge.py` script; its arguments after `<id>` joined by spaces, as
  ssh does; an empty line: a login shell, `shell` channel). The instance
  compares the ticket in constant time (as `same_secret()`), consumes it,
  opens the channel (`exec`, or `pty` of that size then `exec`/`shell`),
  and answers one line: `OK` (or `OK tty` when the ticket requested a PTY)
  or `ERR <message>` (then closes). Any other first line, a bad, used or
  expired ticket: `ERR` and close.
- **Frames** after `OK`, both ways: 1 byte type, 4 bytes length (big
  endian), payload of at most 32 KiB.
  - relay to instance: `I` stdin data; `E` stdin closed (empty); `W`
    window size (4 bytes: rows, cols, two big-endian `uint16`).
  - instance to relay: `O` stdout data; `R` stderr data; `X` exit status
    (4 bytes, big-endian signed; -1 when killed or unknown), then the
    instance closes the socket.
  - socket closed without `X` (link lost, instance gone): the relay prints
    `lookinfiles relay: connection lost` on stderr and exits 255, as ssh.
- **Flow control (instance side).** Stop reading the channel while more
  than 256 KiB wait for the relay's socket; stop reading the socket while
  the channel does not accept more (libssh's partial write in
  non-blocking mode). Each direction waits on its own, the link thread
  never does.
- **Relay side.** A separate process with nothing else to do: blocking I/O
  is fine there (one thread stdin to socket, the main one socket to
  stdout/stderr). With a tty: raw mode (Linux `cfmakeraw()`, restored at
  exit; Windows console mode with `ENABLE_VIRTUAL_TERMINAL_INPUT`, without
  line input, echo and processed input; for the output side and the
  console attachment, see step 4). Without a tty on Windows: stdin and
  stdout in binary mode (`_setmode(_O_BINARY)`). On Windows the helper
  takes its arguments from `g_win32_get_command_line()` (UTF-8), never
  main()'s `argv` (ANSI code page: an accent in the command would reach
  the server as invalid UTF-8), and its standard handles from the C
  descriptors (`_get_osfhandle(0)`, `GetStdHandle()` only as a fallback):
  GLib passes a child's pipes that way, and in this GUI program
  `GetStdHandle(STD_INPUT_HANDLE)` gave none, so stdin seemed to end at
  once (a kernel or language server got EOF before its first command).
  Window size: Linux
  `SIGWINCH` + `TIOCGWINSZ`; Windows has no signal, so poll
  `GetConsoleScreenBufferInfo()` every 250 ms (ConPTY updates it on
  resize) and send `W` when it changes.
- **Never a secret** goes through the relay: the link is authenticated
  before the ticket is issued. The relay logs only byte counts and
  ends (`relay helper:` lines in `LOOKINFILES_SSH_LOG`, an absolute path:
  its current folder may differ), never what goes through.
- **Tests** (`rust/lookin/tests/unit/core/ssh_relay.rs`, against the libssh test server in
  `rust/lookin/tests/unit/support/ssh_test_server.rs`, which has fixed commands `hello`, `exit42`,
  `echo`, `flood`, `hang` and a pty shell): frames round-trip, exit status
  passed on, stderr kept apart, ticket used
  twice / expired / wrong refused, ticket file `0600` and gone after use,
  a relay that stops reading does not
  stall another channel of the same link, link lost gives exit 255.

### Tests (`rust/lookin/tests/unit/core/ssh_link.rs`, `rust/lookin/tests/unit/core/ssh_channel.rs`)

The sandbox has no sshd. libssh ships a server API (`libssh/server.h`): a
test server on a loopback port with a generated host key, password and
public-key auth, `exec` that runs a fixed set of commands, the `sftp`
subsystem bridged to the in-test POSIX SFTP server already used by
the sftp suite. Cover: password once for many channels, wrong
password, unknown then known host key, changed host key refused, channel
streams under load (a slow reader does not stall another channel), lost
connection fails every channel, ASan clean.

## Risks and open questions

- **ssh_config coverage**: libssh reads Host, HostName, User, Port,
  IdentityFile, ProxyJump, but not every option. Exotic setups
  (complex ProxyCommand, GSSAPI, certificates, FIDO keys) may differ from
  `ssh.exe`. Fallback: a per-machine "use the ssh program" switch.
- **Windows ssh-agent**: whether libssh talks to the Windows OpenSSH agent
  (named pipe `\\.\pipe\openssh-ssh-agent`) must be checked first; if not,
  key-with-agent users would get a passphrase prompt per connection
  (still once per link, not per command).
- **Security**: host-key checking and secret handling move into the
  application; review them as such (no secret in logs, wiped buffers,
  relay token compared in constant time as `same_secret()`).
- **Size**: about as big as the sshfs removal; ~1 500 lines plus tests.
  Steps 1–2 alone remove nearly every prompt and are worth shipping first.
- **Testing**: only possible against a real server on the user's Windows
  machine; each step needs their test before the next.
