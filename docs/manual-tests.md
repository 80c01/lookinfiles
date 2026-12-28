# Tests to do by hand

What the automatic tests cannot check, or did not check yet, after the work
on unsafe code of December 2026. Tick a line when it is done, with the
date; add a line when a change ships without its manual test.

Already checked on Linux at `889315e83`: `make check`, `make ui-test`,
`make ui-shots` (441 screenshots compared with `71f506233`: only the clock
and the instant of the capture differ).

A failure: note the step, the message of the terminal, and the backtrace
(`RUST_BACKTRACE=1`).

## 1. Windows, `main`

The Windows-only code (`*_windows.rs`, WebView2) is compiled by the
"packages" workflow only, and nobody ran it since the change.

- [ ] The "packages" workflow is green (it builds the Windows package).
- [ ] The program starts, and `Ctrl+Q` quits it.
- [ ] A terminal (`terminal/vt_pty_windows.rs`): type a command with accents,
      resize the panel, `Ctrl+C`, close the tab while a command runs.
- [ ] A browser tab (`preview/web_view.rs`): open a page, follow a link, go
      back and forward, reload, close the tab.
- [ ] The Machines view lists the disks and the WSL distributions; one opens.
- [ ] The System Monitor shows figures that move.
- [ ] Drag a tab to another panel, then with `Shift` held.

## 2. The safe libssh modules, on Windows

Merged on 2026-12-26 before these steps were done: the link, its channels and
the relay are rewritten, and libssh is the default transport on Windows. The
steps are in [remote-todo.md](remote-todo.md#to-test-on-windows).

- [ ] The six steps on Windows.
- [ ] The same steps on Linux with `LOOKINFILES_SSH_LIBSSH=1`.

## 3. A real OpenSSH server, `main`

The unit tests use a server of their own. The owner used a real server from
Linux on 2026-12-26: it works. The steps below were not noted one by one.

- [ ] Connect, browse, open and save a file, copy a large file both ways.
- [ ] Cancel a copy halfway: no partial file left under the final name.
- [ ] A build or test task (`F7`): its output, a failing one, Stop.
- [ ] The Git tab and a search in the files of the machine.
- [ ] With OpenSSH, a machine absent from `~/.ssh/known_hosts`: a dialog shows
  its fingerprint; No does not connect, Yes connects and is remembered.
- [ ] Cut the network, then reconnect.
- [ ] From Windows: the Git tab of a repository of the machine still shows its
  history (names with `\` or `:` are refused in the copy of its `.git`), and a
  file with `\` in its name is not listed.

## 4. Browser tabs with WebKitGTK, Linux

- [ ] Open a page, follow a link, go back and forward, reload, zoom.
- [ ] A link that opens a new window opens a tab.
- [ ] Close the tab while the page loads; quit with a tab open.
- [ ] A `mailto:` link asks before the mail program opens; Cancel, then the
  same link asks again only after a reload. A local page linking to a `.zip`
  beside it does not open it. The same on Windows, with an `.exe`.

## 5. Real use, Linux

Rewritten screens where the scenario shows little:

- [ ] Debugger: a breakpoint, step, look at variables, stop.
- [ ] A notebook: run cells, interrupt, restart the kernel, save.
- [ ] Rename a symbol and list its references with a language server.
- [ ] Notes and Canvas: create, edit, move the file, reopen.
- [ ] A video with sound and subtitles: play, seek, change tab.
- [ ] Workspaces: switch between two of them, quit, start again: the tabs,
      splits and terminals are back.
- [ ] The interface in French: dialogs and messages with numbers read well.

## 6. New previews on real files, Linux

Tested on small generated files (`tests/fixtures/preview`) only:

- [ ] A comic: `.cbz`, `.cbr` and `.cb7` of a real one, `PgDn` / `PgUp`, `+` / `-`.
- [ ] A shortcut (`.lnk`) copied from Windows, and one of a network folder.
- [ ] A track recorded by a watch or a phone (`.gpx`), a `.kmz` of Google
      Earth: `+` / `-`, `m` for the tree, in a light and a dark theme.
- [ ] A large `.gguf` or `.safetensors` file, from a remote machine too.
- [ ] A bibliography of some hundred references: sort by a column, filter.
- [ ] A `.psd` of Photoshop (RGB and CMYK), a `.kra`, a `.ora`, and a `.pages`,
      `.numbers` and `.key` of a Mac: the picture and the layers.
- [ ] A `.har` saved by Firefox and by Chrome: sort by time, filter, `m`.
- [ ] A `.rpm`, `.whl` and `.apk` as published: name, version, dependencies.
- [ ] A `.fb2` in Russian, a `.mobi` and a `.azw3` with pictures (some are packed
      with Huffman codes), one protected by DRM.
- [ ] A large `.parquet`, `.arrow`, `.orc` or `.avro` of a real tool (Spark, pandas):
      it opens at once, the first rows are right.
- [ ] A NetCDF 4 file and a MATLAB 7.3 `.mat`: the tree, the attributes.
- [ ] A Word, a PowerPoint and an Excel document of Office with charts, compared
      with Office: colours, axes, legend; a chart sheet, a 3D chart.
- [ ] An `.emf` and a `.wmf` of Office or of a CAD program, alone and inside a
      `.docx`, a `.pptx` and an `.rtf`; `+` / `-`.
- [ ] A scanned book (`.djvu`) with a text layer: pages, `m` for the text, and
      the message without DjVuLibre.
- [ ] A `.gv` file and a Markdown with `dot` blocks, with and without Graphviz;
      `+` / `-` and `m` on the file.
- [ ] An `.rtf` of Word and one of WordPad or TextEdit: pages, lists, tables, `m`.

## 7. Security fixes of 0.43.1

- [ ] Windows: a Markdown, HTML and Org file naming `\\host\share\a.png` or
      `file://host/a.png`: no connection to the host (Wireshark, port 445).
- [ ] Windows: a `synctex.exe` beside a PDF, a `ctags.exe` in the folder the
      program is started from: neither runs.
- [ ] Windows: a page calling `window.open()` by itself opens no tab, a click on
      a `target="_blank"` link does.
- [ ] Windows: a file `a:b.txt` of a remote machine opens.
- [ ] A page with an `<a download>` link clicked by a script: nothing is written
      in the Downloads folder, the question to open the address appears.
- [ ] A machine of `~/.ssh/config` with `ProxyJump` and `HostName`: it connects,
      with OpenSSH and with libssh.
- [ ] A notebook with a `.venv` on a remote machine: asked once, then its kernel.
