# Remote machines: what is left

Remote machines are read without sshfs: one SSH connection per machine
(the built-in libssh by default on Windows, an OpenSSH master connection
elsewhere; the Preferences choose when libssh is built in, see
[remote-libssh.md](remote-libssh.md)), files over SFTP (`core/vfs.rs`), and
commands run there through it (`vfs_exec_output()`, `vfs_spawn_process()`). Search in files, Go to File, Deep Search,
Disk Usage, the Git tab, Git badges and the language servers all work on a
remote machine (see the user guide, `docs/user-guide/remote.md`), and so do the build and
test tasks, LaTeX documents included. This page
lists what does not, or not fully, to come back to later.

## To test on Windows, then merge

The branch `ssh-safe` rewrites the libssh link, its channels and the relay
in safe Rust (December 2026). Its unit tests pass on Linux; it was neither
compiled nor run on Windows, nor tried against a real OpenSSH server. It is
merged into `main` once this works on Windows, run with
`LOOKINFILES_SSH_LOG=ssh.log` (`LOOKINFILES_SSH_LIBSSH=1` tries the same
code on Linux):

1. Connect with a password, with a key that has a passphrase, and to an
   unknown machine (accept its key, then refuse it).
2. Browse; open and save a large file.
3. A terminal: accents, resizing, Ctrl+C, a full-screen program.
4. A command that prints without end in the terminal while browsing:
   nothing else freezes.
5. A remote notebook and a remote language server.
6. Cut the network (the loss is reported within about a minute),
   reconnect, quit while connecting.

## Not available yet

- **Open With Default App.** Refused with a status bar message
  (`files_menu.rs`, `remote_path_refuse()`). Opening a cached copy was ruled
  out: the edits made in the other application would not go back to the
  machine.

## Known limits

- **Build and test tasks** (`F7`, `task_remote`): run without a terminal,
  so a task still running when the application quits is not stopped on
  the machine (the connection closing does not end it); Stop needs `pkill`
  there (procps) to reach the programs the task started.
- **Notebooks**: the pictures of the Markdown cells of a remote notebook
  are not shown. Those cells are rendered on the interface thread, where
  `image_file_local()` gives nothing for a remote file (never a wait for
  the network there).
- **Git tab** (`git_mirror`, a local copy of `.git`):
  - the Repository view shows the path of the copy's `.git/config` (in
    `~/.cache/lookinfiles/git-mirrors`), not the one on the machine;
  - a `.git` that is a file (a secondary worktree, a submodule) is not
    handled;
  - Git LFS objects are not copied.
- **GNU find**: Deep Search, Disk Usage and the copy of `.git` use
  `find -printf`, so they work on Linux machines, not on macOS or BSD ones
  (the Diagnostics tab says whether a machine's `find` is GNU find).
- **Waits on the interface thread**: a few calls still wait for the
  network there (`vfs_file_test()` while navigating, `vfs_remote_dir()`
  when the first language server of a machine starts): short freezes on a
  slow or broken connection.
- **Windows with the `ssh` program**: the Windows packages are built with
  `libssh`, which shares one connection per machine for every channel
  (SFTP, commands, kernels, language servers and terminals). A build
  without `libssh`, or the `ssh` program chosen in the Preferences (or
  `LOOKINFILES_SSH_LIBSSH=0`), falls back to `ssh.exe`, which has no master
  connection: each session connects on its own and may ask for the
  password again (a key with ssh-agent avoids it).

## Beyond remote machines

- The explorer has no copy / paste nor drag and drop of files, even for
  local folders. A new feature, which would also carry files between this
  computer and a remote machine.
