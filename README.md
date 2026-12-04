# LookinFiles — look in your files

[![CI](https://github.com/80c01/lookinfiles/actions/workflows/ci.yml/badge.svg)](https://github.com/80c01/lookinfiles/actions/workflows/ci.yml)
[![Packages](https://github.com/80c01/lookinfiles/actions/workflows/packages.yml/badge.svg)](https://github.com/80c01/lookinfiles/actions/workflows/packages.yml)
[![Release](https://img.shields.io/github/v/release/80c01/lookinfiles)](https://github.com/80c01/lookinfiles/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

LookinFiles is a keyboard-driven file explorer for people who want to see
inside their files without opening another program. Select a file and it
appears at once, rendered: source code, Markdown, PDF, Office documents,
archives, databases, certificates, binaries and many more. When a look is not
enough, edit it beside the preview in Notepad, Emacs or Vim mode, or run
commands in the built-in terminal. A native C and GTK 4 application for Linux
and Windows, with a VS Code look.

![LookinFiles in action: previews, split preview, notebooks, LaTeX, debugger, Git, workspaces, layouts and themes](docs/demo.webp)

![LookinFiles showing a Markdown preview](docs/screenshot.png)

## Features

- **Preview almost any file**, with no external tool: source code with syntax
  highlighting, Markdown, Org-mode, PDF, images, video, Office documents,
  mail and mailboxes, archives, databases, certificates, ELF binaries, and a
  hex dump for the rest.
- **Edit in place**: tabs you can split in every direction, each in Notepad,
  Emacs or Vim mode (with a full Vim grammar), Org-mode editing, and go to
  definition and references (built-in index, ctags or a language server),
  formatting and code actions from the server, and a command palette
  (`Ctrl+Shift+P`).
- **Build, test and debug**: `F7` runs the project's task (make, cmake,
  cargo, npm... or your own in `.lookinfiles/tasks.toml`), its messages
  clickable in a Build tab and in Problems; `F5` debugs the program with
  lldb-dap, GDB or debugpy: breakpoints, steps, call stack and variables.
- **Jupyter notebooks** edited cell by cell, run in their kernel (in the
  project's virtual environment, with completion), tables and HTML shown as
  such, and **LaTeX** documents compiled on save, the PDF following the
  cursor and a `Ctrl+Click` in the PDF opening the source there.
- **Tagbar**: the symbols of a code file, or the headings of a Markdown, Org,
  HTML or office document, beside the text; click one to jump to it.
- **Browser tabs for web development** (WebKitGTK on Linux, WebView2 on Windows): open a page, a local
  HTML file or a dev server in a tab of the preview panel, beside your editor
  and terminal. Press `F5` to reload after saving.
- **Terminal built in** (VTE on Linux, ConPTY on Windows): shell panes next to the preview and the
  editors.
- **Find fast**: fuzzy file finder (`Ctrl+P`) and search in files
  (`Ctrl+Shift+F`).
- **Git**: status badges in the tree, change bars in the gutter, and a Git
  tab with the history and the changes to stage, unstage, discard and commit.
- **Four explorer views**: files, bookmarks (folders, files, web pages and
  saved workspaces), notes (plain text, Markdown, Org, Canvas) and machines:
  this computer and SSH machines, each with its disks, WSL distributions and
  Docker or Podman containers.
- **Remote machines** over SSH, with no mount: files read and saved over
  SFTP, and Git, search, language servers, notebook kernels, tasks and
  terminals run on the machine.
- **Canvas notes**: a free page of text boxes, pictures, shapes, tables,
  lines and arrows that follow the blocks they join, saved automatically
  and exportable as a picture.
- **Workspaces**: up to eight, each with its own folder, panels, editors and
  terminals, restored at the next launch. Save one as a **bookmark** to
  reopen that whole session later, in a new workspace. Save panel
  arrangements as named **layouts** and switch between them with `Alt+L`.
- **System Monitor**: a CPU chart in the top bar opens a tab with CPU,
  memory, disks, network and processes.
- **Diagnostics tab**: what this computer or a remote machine is missing
  (libraries, compilers, language servers...), with the command to install
  it.
- **Keyboard first**: the same key for the same action in every view, and a
  cheat sheet on `?`.
- **Themes and fonts**: Dark Modern, Light Modern, High Contrast Dark, six
  decade themes, Dark LightRed, or your own INI file.

## Quick start

```bash
sudo apt install build-essential pkg-config libgtk-4-dev libgit2-dev cargo
make
./lookinfiles .
```

Press `F1` for the user guide, `?` for the shortcuts, `Alt+Left` / `Alt+Right` to move between
panels, `Ctrl+Q` to quit.

## Installation

### Requirements

| Component | Package (Debian / Ubuntu) | Needed for |
|---|---|---|
| GTK 4.12 or newer | `libgtk-4-dev` | Required |
| libgit2 1.1 or newer | `libgit2-dev` | Required (status badges, change bars, Git tab) |
| C compiler, make, pkg-config | `build-essential pkg-config` | Required |
| Rust 1.77 or newer (cargo) | `cargo` (Ubuntu 24.04 has 1.75: use [rustup](https://rustup.rs)) | Required ([docs/rust.md](docs/rust.md)) |
| VTE for GTK 4 | `libvte-2.91-gtk4-dev` | Embedded terminal |
| GtkSourceView 5 | `libgtksourceview-5-dev` | Syntax highlighting |
| poppler-glib | `libpoppler-glib-dev` | PDF preview |
| SQLite | `libsqlite3-dev` | Database preview |
| libarchive | `libarchive-dev` | 7z, RAR, xz, zstd, ISO, RPM listings |
| libzstd | `libzstd-dev` | ZSTD-compressed Apache Parquet files |
| libjpeg (libjpeg-turbo) | `libjpeg-dev` | Faster JPEG photo preview |
| libwebp | `libwebp-dev` | WebP pictures, animated ones too |
| WebKitGTK 6.0 | `libwebkitgtk-6.0-dev` | Browser tabs |
| GStreamer base libraries | `libgstreamer-plugins-base1.0-dev` | Video player: choice of audio track and subtitles |
| gettext | `gettext` | Translations (`msgfmt`; without it the interface is in English) |
| libssh | `libssh-dev` | One shared SSH connection per machine (the default on Windows) |
| OpenSSH client | `openssh-client` | Remote machines (run time) |
| librsvg | `librsvg2-common` | Icons (run time; usually installed with GTK, missing on minimal systems) |

Everything below the first four rows is optional: the Makefile detects what
is installed, and a missing feature shows a notice instead. `make deps`
lists what was found and the package to install for each missing library;
the same list is printed after each build.

To install every optional library at once:

```bash
sudo apt install libvte-2.91-gtk4-dev libgtksourceview-5-dev \
  libpoppler-glib-dev libsqlite3-dev libarchive-dev libzstd-dev libjpeg-dev libwebp-dev libwebkitgtk-6.0-dev \
  libgstreamer-plugins-base1.0-dev libssh-dev gettext openssh-client \
  librsvg2-common
```

### Build

```bash
make         # creates ./lookinfiles (objects in build/)
make clean   # removes both
```

The default flags are `-O2 -g`. `CFLAGS` and `LDFLAGS`, given on the
command line or in the environment, replace them; `CFLAGS_EXTRA` adds to
them. Changing flags rebuilds everything.

```bash
make CFLAGS="-O0 -g"                   # debug build
make CFLAGS_EXTRA=-Werror              # fail on any warning
make CFLAGS_EXTRA=-fsanitize=address   # AddressSanitizer
```

### Install

```bash
sudo make install     # into /usr/local (binary, menu entry, icon)
sudo make uninstall
make install PREFIX=/usr DESTDIR=pkgroot   # staging directory for packages
make dist             # lookinfiles-<version>.tar.gz of the last commit
```

### Windows Download

Each [release](../../releases) ships a portable `.zip` and a single-file
`lookinfiles-<version>-windows-x86_64.exe`. The executable is not code-signed
yet, so Microsoft SmartScreen may warn that it "isn't commonly downloaded" or
that "Windows protected your PC". To run it anyway:

1. In Edge, open the download's `…` menu, choose **Keep**, then
   **Show more** → **Keep anyway**.
2. When starting the `.exe`, click **More info** → **Run anyway**.

Only do this for files downloaded from this repository's releases page.

### Windows Build

LookinFiles builds natively on Windows using MSYS2 UCRT64:

```bash
make             # creates lookinfiles.exe
make windows-zip # packages build/lookinfiles-<version>-windows-x86_64.zip
make windows-exe # the same in one file: build/lookinfiles-<version>-windows-x86_64.exe
```

Browser tabs on Windows use Microsoft WebView2: run
`sh packaging/windows/fetch_webview2.sh` once before `make` to get its SDK.

See [packaging/windows/README.md](packaging/windows/README.md) for prerequisites and setup details.

## Usage

```bash
./lookinfiles                     # reopen the last session (else the current directory)
./lookinfiles /path/to/directory  # start in a directory
./lookinfiles path/to/file.txt    # edit a file
./lookinfiles --editor vim        # mode of new editor tabs: notepad, emacs or vim (-e)
./lookinfiles --note Work/Ideas   # open or create a note (-n)
./lookinfiles --size 1920x1080    # window size (-s)
./lookinfiles --fullscreen        # (-f)
./lookinfiles --help              # (-h)
./lookinfiles --version           # (-V)
```

The session (workspaces, folders, explorer view, open files and notes and where they were, panels, split sizes, terminal panes) is saved when LookinFiles quits.

### Essential shortcuts

| Key | Action |
|---|---|
| `F1` | User guide (Help tab) |
| `?` | Cheat sheet with every shortcut of the current mode |
| `Ctrl+P` | Go to a file of the project |
| `Ctrl+Shift+F` | Search in files |
| `Ctrl+Shift+P` | Command palette |
| `F7` / `Shift+F7` | Run the project's task / choose it |
| `F5` | Start debugging / continue |
| `Enter` / `e` | Open the selected file in an editor tab |
| `m` | Rendered / raw preview |
| `a` / `F2` / `d` / `u` | New file / rename / trash / undo |
| `Ctrl+T` | Terminal pane |
| `Alt+1` … `Alt+8` | Switch workspace |
| `Ctrl+,` | Preferences |
| `Alt+T` | Themes and fonts |
| `Ctrl+Q` | Quit |

The full reference, per view and per editor mode (Notepad, Emacs, Vim,
Org-mode), is in [docs/keyboard.md](docs/keyboard.md).

## Documentation

| Guide | Content |
|---|---|
| [User guide](docs/user-guide/README.md) | How to use every feature, one topic per page |
| [Keyboard reference](docs/keyboard.md) | Every shortcut, by panel and editor mode |
| [Previews](docs/previews.md) | Supported formats and their limits |
| [Code navigation](docs/code-nav.md) | Definitions, references, language servers |
| [Debugging](docs/user-guide/debugging.md) | Debug adapters, breakpoints, the Debug tab |
| [Remote machines](docs/user-guide/remote.md) | SSH machines, disks, WSL, containers |
| [Configuration and themes](docs/configuration.md) | `~/.config/lookinfiles/`, `lsp.ini`, writing a theme |

## Configuration

Settings live in `~/.config/lookinfiles/` (`$XDG_CONFIG_HOME` is honoured).
Most of them are written by the application itself (`Ctrl+,` opens the
Preferences); the files you may edit by hand are:

- `themes/*.ini`: your themes (`Alt+T` → **Save As…** writes a complete one
  to start from; the themes of [`themes/`](themes/) are built in).
- `.lookinfiles/tasks.toml` in a project: its own build and test tasks.
- `lsp.ini`: which language server to start per language (Preferences →
  Code navigation → **Edit lsp.ini** opens it).

See [docs/configuration.md](docs/configuration.md) for every file and the
theme format.

## Contributing

Contributions are welcome: read [CONTRIBUTING.md](CONTRIBUTING.md) for the
build, the code rules and the pull request checklist. Release history is in
[CHANGELOG.md](CHANGELOG.md); security issues go through
[SECURITY.md](SECURITY.md).

## License

LookinFiles is released under the MIT License (see [LICENSE](LICENSE)).
The bundled toolbar icons come from
the GNOME Adwaita icon theme and keep their own license (CC-BY-SA 3.0 or
LGPL 3, and CC-BY-SA 4.0), and the file-type icons come from Seti UI (MIT);
see [icons/COPYING](icons/COPYING).

The PDF preview uses poppler-glib, which is GPL: a binary built with it and
distributed must follow the GPL terms. The other libraries (GTK, VTE,
GtkSourceView, WebKitGTK, GStreamer) are LGPL.

LookinFiles is an independent project, not affiliated with or endorsed by
Microsoft. "VS Code" and "Visual Studio Code" are Microsoft trademarks, used
here only to describe the look.
