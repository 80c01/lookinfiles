# Makefile for LookinFiles, a GTK 4 file explorer
#
# Each source file is compiled to its own object in build/ with automatic
# header dependency tracking (-MMD -MP): editing a header rebuilds every
# file that includes it, and only those files.

CC = gcc
PKG_CONFIG ?= pkg-config

# CFLAGS and LDFLAGS are left to the user and to packagers (make CFLAGS=-O0,
# or the environment); CFLAGS_EXTRA adds to them (make CFLAGS_EXTRA=-Werror).
# The flags the build needs are in APP_CFLAGS and LIBS, always added.
CFLAGS ?= -O2 -g
LDFLAGS ?=
CFLAGS_EXTRA ?=

# Required: GTK 4 (libgit2 is built into the program by the git2 crate: docs/rust.md)
APP_CFLAGS = -Wall -Wextra -Isrc `$(PKG_CONFIG) --cflags gtk4`
LIBS = `$(PKG_CONFIG) --libs gtk4` -lm
DEPFLAGS = -MMD -MP

# Optional embedded terminal: enabled automatically when vte-2.91-gtk4 is installed.
# On Windows (no VTE) the built-in terminal is used instead (rust/lookin/src/terminal/term_widget.rs
# on ConPTY, under the VTE API: HAVE_VTE means "a terminal is available");
# BUILTIN_TERM=yes uses it on other systems too.
HAVE_VTE != $(PKG_CONFIG) --exists vte-2.91-gtk4 2>/dev/null && echo yes || echo no
ifeq ($(OS),Windows_NT)
BUILTIN_TERM ?= yes
else
BUILTIN_TERM ?= no
endif
ifeq ($(BUILTIN_TERM),yes)
APP_CFLAGS += -DHAVE_VTE -DHAVE_BUILTIN_TERM
else ifeq ($(HAVE_VTE),yes)
APP_CFLAGS += -DHAVE_VTE `$(PKG_CONFIG) --cflags vte-2.91-gtk4`
LIBS += `$(PKG_CONFIG) --libs vte-2.91-gtk4`
endif

# Optional syntax highlighting: enabled automatically when gtksourceview-5 is installed
HAVE_GSV != $(PKG_CONFIG) --exists gtksourceview-5 2>/dev/null && echo yes || echo no
ifeq ($(HAVE_GSV),yes)
APP_CFLAGS += -DHAVE_GSV `$(PKG_CONFIG) --cflags gtksourceview-5`
LIBS += `$(PKG_CONFIG) --libs gtksourceview-5`
endif

# Optional PDF rendering: enabled automatically when poppler-glib is installed
HAVE_POPPLER != $(PKG_CONFIG) --exists poppler-glib 2>/dev/null && echo yes || echo no
ifeq ($(HAVE_POPPLER),yes)
APP_CFLAGS += -DHAVE_POPPLER `$(PKG_CONFIG) --cflags poppler-glib`
LIBS += `$(PKG_CONFIG) --libs poppler-glib`
endif

# Optional SQLite database preview: enabled automatically when sqlite3 is installed
HAVE_SQLITE != $(PKG_CONFIG) --exists sqlite3 2>/dev/null && echo yes || echo no
ifeq ($(HAVE_SQLITE),yes)
APP_CFLAGS += -DHAVE_SQLITE `$(PKG_CONFIG) --cflags sqlite3`
LIBS += `$(PKG_CONFIG) --libs sqlite3`
endif

# Optional ZSTD-compressed Parquet pages: enabled automatically when libzstd is installed
HAVE_ZSTD != $(PKG_CONFIG) --exists libzstd 2>/dev/null && echo yes || echo no
ifeq ($(HAVE_ZSTD),yes)
APP_CFLAGS += -DHAVE_ZSTD `$(PKG_CONFIG) --cflags libzstd`
LIBS += `$(PKG_CONFIG) --libs libzstd`
endif

# Optional fast JPEG decoding at the size shown (src/media/jpeg_decode.c):
# enabled automatically when libjpeg (libjpeg-turbo) is installed
HAVE_LIBJPEG != $(PKG_CONFIG) --exists libjpeg 2>/dev/null && echo yes || echo no
ifeq ($(HAVE_LIBJPEG),yes)
APP_CFLAGS += -DHAVE_LIBJPEG `$(PKG_CONFIG) --cflags libjpeg`
LIBS += `$(PKG_CONFIG) --libs libjpeg`
endif

# Optional WebP decoding, animations included (src/media/webp_decoder.c):
# enabled automatically when libwebpdemux (libwebp) is installed
HAVE_WEBP != $(PKG_CONFIG) --exists libwebpdemux libwebp 2>/dev/null && echo yes || echo no
ifeq ($(HAVE_WEBP),yes)
APP_CFLAGS += -DHAVE_WEBP `$(PKG_CONFIG) --cflags libwebpdemux libwebp`
LIBS += `$(PKG_CONFIG) --libs libwebpdemux libwebp`
endif

# Optional browser tabs: enabled automatically when webkitgtk-6.0 is installed.
# WebKit is not linked into the program: src/preview/web_engine_webkit.c is
# built as a module, build/lookinfiles-webkit.so, opened at the first browser
# tab (rust/lookin/src/preview/web_engine.rs; about 30 MB and 30 ms of start-up saved).
HAVE_WEBKIT != $(PKG_CONFIG) --exists webkitgtk-6.0 2>/dev/null && echo yes || echo no
MODULE_SRCS = src/preview/web_engine_webkit.c
WEBKIT_MODULE =
ifeq ($(HAVE_WEBKIT),yes)
APP_CFLAGS += -DHAVE_WEBKIT `$(PKG_CONFIG) --cflags gmodule-2.0`
LIBS += `$(PKG_CONFIG) --libs gmodule-2.0`
WEBKIT_CFLAGS = `$(PKG_CONFIG) --cflags webkitgtk-6.0`
WEBKIT_LIBS = `$(PKG_CONFIG) --libs gtk4 webkitgtk-6.0`
WEBKIT_MODULE = $(BUILD_DIR)/lookinfiles-webkit.so
endif

# Browser tabs on Windows (no WebKitGTK there): Microsoft WebView2, enabled
# automatically when its SDK is in WEBVIEW2_DIR (packaging/windows/fetch_webview2.sh).
# Only WebView2.h is used to build; WebView2Loader.dll is loaded at run time from
# the executable's folder (make windows-zip copies it there).
WEBVIEW2_DIR ?= deps/webview2
HAVE_WEBVIEW2 = no
ifeq ($(OS),Windows_NT)
ifneq ($(HAVE_WEBKIT),yes)
ifneq ($(wildcard $(WEBVIEW2_DIR)/build/native/include/WebView2.h),)
HAVE_WEBVIEW2 = yes
APP_CFLAGS += -DHAVE_WEBVIEW2 -isystem $(WEBVIEW2_DIR)/build/native/include
LIBS += -lole32
endif
endif
endif

# Optional archive formats (7z, RAR, xz, bzip2, zstd, ISO...): enabled automatically with libarchive
HAVE_LIBARCHIVE != $(PKG_CONFIG) --exists libarchive 2>/dev/null && echo yes || echo no
ifeq ($(HAVE_LIBARCHIVE),yes)
APP_CFLAGS += -DHAVE_LIBARCHIVE `$(PKG_CONFIG) --cflags libarchive`
LIBS += `$(PKG_CONFIG) --libs libarchive`
endif

# Optional GStreamer video player (choice of audio and subtitle tracks):
# enabled automatically when the GStreamer base libraries are installed
GST_PKGS = gstreamer-1.0 gstreamer-app-1.0 gstreamer-video-1.0 gstreamer-tag-1.0
HAVE_GSTREAMER != $(PKG_CONFIG) --exists $(GST_PKGS) 2>/dev/null && echo yes || echo no
ifeq ($(HAVE_GSTREAMER),yes)
APP_CFLAGS += -DHAVE_GSTREAMER `$(PKG_CONFIG) --cflags $(GST_PKGS)`
LIBS += `$(PKG_CONFIG) --libs $(GST_PKGS)`
endif

# Optional shared SSH connections (libssh, src/core/ssh_link.c):
# enabled automatically when libssh is installed
HAVE_LIBSSH != $(PKG_CONFIG) --exists libssh 2>/dev/null && echo yes || echo no
LIBSSH_SRCS = src/core/ssh_trace.c src/core/ssh_link_exec.c src/core/ssh_relay_helper.c
RELAY_MAIN_SRC = src/core/ssh_relay_main.c
ifeq ($(HAVE_LIBSSH),yes)
APP_CFLAGS += -DHAVE_LIBSSH `$(PKG_CONFIG) --cflags libssh`
LIBS += `$(PKG_CONFIG) --libs libssh`
LIBSSH_OBJS = $(BUILD_DIR)/ssh_link.o $(BUILD_DIR)/ssh_channel.o $(BUILD_DIR)/ssh_watch.o $(BUILD_DIR)/ssh_trace.o $(BUILD_DIR)/ssh_link_exec.o $(BUILD_DIR)/ssh_relay.o $(BUILD_DIR)/ssh_relay_helper.o
else
LIBSSH_OBJS =
endif

# Installation prefix (make install PREFIX=/usr): also tells the binary where
# the translations are installed (src/core/i18n.c looks next to it first)
PREFIX ?= /usr/local
DATADIR = $(PREFIX)/share
LOCALEDIR = $(DATADIR)/locale
APP_CFLAGS += -DLOCALEDIR=\"$(LOCALEDIR)\"
# Modules opened at run time (src/core/module_path.c)
MODULEDIR = $(PREFIX)/lib/lookinfiles
APP_CFLAGS += -DMODULEDIR=\"$(MODULEDIR)\"

# Release version: can be overridden via make VERSION=... or environment.
# Defaults to git tags (e.g. v0.4.2 -> 0.4.2), falling back to src/core/app_paths.h.
VERSION != sh tools/version.sh 2>/dev/null || sed -n 's/^\#define APP_VERSION *"\(.*\)"/\1/p' src/core/app_paths.h 2>/dev/null || echo "0.6.0"
APP_CFLAGS += -DAPP_VERSION=\"$(VERSION)\"

# Windows platform detection
ifeq ($(OS),Windows_NT)
EXE = .exe
# -mwindows suppresses the background cmd terminal window in release builds
# (added to ALL_LDFLAGS below, once it is defined)
WINDOWS_SUBSYSTEM ?= -mwindows
# System Monitor (sysstat_host_windows.rs): network table, process memory, accounts
LIBS += -liphlpapi -lpsapi -ladvapi32
# Socket watch of the libssh link (ssh_watch_windows.rs): WSAPoll
LIBS += -lws2_32
else
EXE =
endif

TARGET = lookinfiles$(EXE)
BUILD_DIR = build

# Rust (rust/, docs/rust.md): the program is the Rust binary of
# rust/lookinfiles, linked with the C modules (liblookin_c.a). The modules
# ported to Rust (rust/lookin/src/<dir>/<module>.rs) replace their C file and
# keep its header; the C unit tests and tools link them from liblookin.a.
# Every cargo command starts with +: make hands it its jobserver (with make 4.3,
# else cargo warns "failed to connect to jobserver" and make check fails).
# --locked: the crates of rust/Cargo.lock and no other version, downloaded
# once into ~/.cargo, or taken from rust/vendor in a `make dist` archive.
CARGO ?= cargo
CARGO_TARGET_DIR = $(abspath $(BUILD_DIR))/cargo
# The features of the build options (LOOKIN_HAVE, lower case): the crates of
# the optional libraries (rust/lookin/Cargo.toml)
# (the built-in terminal stands in for VTE: no vte4 crate then)
CARGO_FEATURES = $(addprefix lookin/,$(shell echo '$(if $(filter BUILTIN_TERM,$(LOOKIN_HAVE)),$(filter-out VTE,$(LOOKIN_HAVE)),$(LOOKIN_HAVE))' | tr A-Z a-z))
CARGO_FLAGS = --locked --release --manifest-path rust/Cargo.toml --target-dir $(CARGO_TARGET_DIR) --features '$(CARGO_FEATURES)'
RUST_LIB = $(CARGO_TARGET_DIR)/release/liblookin.a
# The environment of every cargo call, the same each time (a value that
# changed would rebuild the crate): the build options, the paths, the C
# modules and the libraries the program and the unit test binary link
CARGO_ENV = LOOKIN_HAVE="$(LOOKIN_HAVE)" LOOKIN_LOCALEDIR="$(LOCALEDIR)" LOOKIN_MODULEDIR="$(MODULEDIR)" \
	LOOKIN_VERSION="$(VERSION)" LOOKIN_C_LIB_DIR=$(abspath $(BUILD_DIR)) LOOKIN_LINK="$(LDFLAGS) $(WINDOWS_SUBSYSTEM) $(LIBS)"
RUST_BIN = $(CARGO_TARGET_DIR)/release/lookinfiles$(EXE)
# The C headers rust/lookin/build.rs generates tables from count too
RUST_SRCS = $(shell find rust -name '*.rs' -o -name '*.css' -o -name '*.xml' -o -name 'Cargo.*') src/theme/palette.h
# The build options of the C (-DHAVE_SQLITE...), for the Rust: build.rs makes
# them cfgs (have_sqlite...), rust/lookin/build.rs
LOOKIN_HAVE = $(patsubst -DHAVE_%,%,$(filter -DHAVE_%,$(APP_CFLAGS)))
RUST_MODULES = $(filter-out mod,$(basename $(notdir $(wildcard rust/lookin/src/*/*.rs))))
RUST_OBJS = $(RUST_MODULES:%=$(BUILD_DIR)/%.o)
# What a Rust static library needs from the system (rustc --print native-static-libs);
# --gc-sections drops the Rust functions a test does not reach, and the C
# functions they would call
ifeq ($(OS),Windows_NT)
# (-lsynchronization: WaitOnAddress, which the std of Rust uses for its locks;
# winhttp to secur32: the embedded libgit2, as libgit2-sys links it)
RUST_SYSLIBS = -Wl,--gc-sections -lkernel32 -ladvapi32 -lntdll -luserenv -lws2_32 -lbcrypt -lsynchronization \
               -lwinhttp -lrpcrt4 -lole32 -lcrypt32 -lsecur32
else
RUST_SYSLIBS = -Wl,--gc-sections -lgcc_s -lutil -lrt -lpthread -lm -ldl -lc
endif
HAVE_CARGO != command -v $(CARGO) >/dev/null 2>&1 && echo yes || echo no

# -fno-lto last: a distribution's -flto=auto (Arch, Fedora) would leave GCC's
# intermediate code in liblookin_c.a, which the linker of rustc (ld.lld)
# cannot read; the Rust link then misses the C functions
ALL_CFLAGS = $(APP_CFLAGS) $(CPPFLAGS) $(CFLAGS) $(CFLAGS_EXTRA) -fno-lto
ALL_LDFLAGS = $(CFLAGS) $(CFLAGS_EXTRA) $(LDFLAGS)
ifeq ($(OS),Windows_NT)
ALL_LDFLAGS += $(WINDOWS_SUBSYSTEM)
endif

# Everything is rebuilt when the compiler flags change: the stamp file is
# rewritten (and gets newer than the objects) only when they differ.
FLAGS_STAMP = $(BUILD_DIR)/flags
FLAGS_NOW = $(CC) $(ALL_CFLAGS) | $(ALL_LDFLAGS) $(LIBS)
$(shell mkdir -p $(BUILD_DIR); if command -v cmp >/dev/null 2>&1; then printf '%s\n' '$(subst ','\'',$(FLAGS_NOW))' | cmp -s - $(FLAGS_STAMP) || printf '%s\n' '$(subst ','\'',$(FLAGS_NOW))' > $(FLAGS_STAMP); else printf '%s\n' '$(subst ','\'',$(FLAGS_NOW))' > $(FLAGS_STAMP); fi)

# Console-subsystem SSH terminal relay on Windows (ConPTY attaches only to
# console-subsystem executables; lookinfiles.exe itself is -mwindows)
RELAY_TARGET =
ifeq ($(OS),Windows_NT)
ifeq ($(HAVE_LIBSSH),yes)
RELAY_TARGET = lookinfiles-relay.exe
RELAY_OBJS = $(BUILD_DIR)/ssh_relay_main.o $(BUILD_DIR)/ssh_relay_helper.o $(BUILD_DIR)/app_paths.o $(BUILD_DIR)/ssh_trace.o
RELAY_LIBS = `$(PKG_CONFIG) --libs gio-2.0 libssh` -lws2_32
endif
endif

# The C files left (src/<dir>/*.c, docs/rust.md) go into liblookin_c.a; their
# names are unique, so the objects stay flat in build/ (build/<file>.o).
EXCLUDE_SRCS = $(MODULE_SRCS) $(RELAY_MAIN_SRC) $(if $(filter yes,$(HAVE_LIBSSH)),,$(LIBSSH_SRCS))
SRCS = $(filter-out $(EXCLUDE_SRCS),$(sort $(wildcard src/*.c src/*/*.c)))
ifneq ($(filter $(RUST_MODULES),$(notdir $(basename $(SRCS)))),)
$(error modules both in C and in Rust: $(filter $(RUST_MODULES),$(notdir $(basename $(SRCS)))))
endif
OBJS = $(addprefix $(BUILD_DIR)/,$(notdir $(SRCS:.c=.o))) $(BUILD_DIR)/icon_resources.o $(BUILD_DIR)/guide_resources.o $(BUILD_DIR)/theme_resources.o $(BUILD_DIR)/jupyter_resources.o

# Toolbar icons bundled into the binary (icons/, see icons/COPYING and src/theme/icons.c)
GLIB_COMPILE_RESOURCES != $(PKG_CONFIG) --variable=glib_compile_resources gio-2.0
ICON_FILES = $(sort $(wildcard icons/scalable/actions/*.svg icons/sets/*/*.svg))
DEPS = $(OBJS:.o=.d)

all: $(TARGET) $(RELAY_TARGET) $(WEBKIT_MODULE) translations

# The C modules not ported yet (some stay C: jpeg_decode.c, the web engines) and
# the resource objects (icons, guide, themes, Jupyter); the entry point,
# lookin_main, is Rust (rust/lookin/src/app/).
# ar is given a new archive each time (a removed object must not stay in it).
# The list of objects is a prerequisite too: a module ported to Rust leaves it.
C_LIB = $(BUILD_DIR)/liblookin_c.a
OBJS_STAMP = $(BUILD_DIR)/objs
$(shell mkdir -p $(BUILD_DIR); printf '%s\n' $(OBJS) | cmp -s - $(OBJS_STAMP) 2>/dev/null || printf '%s\n' $(OBJS) > $(OBJS_STAMP))
$(C_LIB): $(OBJS) $(OBJS_STAMP)
	$(AR) rcs $@.new $(OBJS) && mv -f $@.new $@

$(RUST_LIB): $(RUST_SRCS) $(FLAGS_STAMP) | $(BUILD_DIR)
	@[ "$(HAVE_CARGO)" = yes ] || { echo "Rust 1.83 or later is required: sudo apt install cargo, or https://rustup.rs"; exit 1; }
	+$(CARGO_ENV) $(CARGO) build $(CARGO_FLAGS) -p lookin

$(TARGET): $(C_LIB) $(RUST_LIB) $(RUST_SRCS) $(FLAGS_STAMP)
	+$(CARGO_ENV) $(CARGO) build $(CARGO_FLAGS) -p lookinfiles
	cp $(RUST_BIN) $@
	@echo "Build succeeded!"
	@ls -lh $(TARGET)
	@PKG_CONFIG=$(PKG_CONFIG) CARGO=$(CARGO) WEBVIEW2_DIR=$(WEBVIEW2_DIR) sh tools/check_deps.sh || true

# Linked as the tests are: the Rust library with the C modules it calls
# (jpeg_decode.c...) and their libraries; --gc-sections keeps only what the
# relay reaches, and a DLL is imported only for the functions it calls
lookinfiles-relay.exe: $(filter-out $(RUST_OBJS),$(RELAY_OBJS)) $(RUST_LIB) $(C_LIB) $(FLAGS_STAMP)
	$(CC) $(CFLAGS) $(CFLAGS_EXTRA) $(LDFLAGS) -mconsole -o $@ $(filter-out $(RUST_OBJS),$(RELAY_OBJS)) -Wl,--start-group $(RUST_LIB) $(C_LIB) -Wl,--end-group $(RELAY_LIBS) $(LIBS) $(RUST_SYSLIBS)

# The WebKit engine module: its own position-independent objects, only the
# table of web_engine_module.h exported (src/preview/web_engine_module.h)
# web_address is in Rust: the module links liblookin.a, its symbols hidden
WEBKIT_MODULE_SRCS = src/preview/web_engine_webkit.c
WEBKIT_MODULE_HDRS = src/preview/web_engine_module.h src/preview/web_engine.h src/preview/web_address.h src/core/i18n.h
$(BUILD_DIR)/lookinfiles-webkit.so: $(WEBKIT_MODULE_SRCS) $(WEBKIT_MODULE_HDRS) $(RUST_LIB) $(FLAGS_STAMP) | $(BUILD_DIR)
	$(CC) $(ALL_CFLAGS) $(WEBKIT_CFLAGS) -fPIC -fvisibility=hidden -shared -o $@ $(WEBKIT_MODULE_SRCS) $(RUST_LIB) -Wl,--exclude-libs,ALL $(ALL_LDFLAGS) $(WEBKIT_LIBS) $(RUST_SYSLIBS)

# Lists the required and optional libraries found (tools/check_deps.sh)
deps:
	@PKG_CONFIG=$(PKG_CONFIG) CARGO=$(CARGO) WEBVIEW2_DIR=$(WEBVIEW2_DIR) sh tools/check_deps.sh

# One static pattern rule per directory of src/: each object is bound to its
# own source (no search path, so an old path in build/*.d cannot win)
define module_dir_rule
$(patsubst $(1)%.c,$(BUILD_DIR)/%.o,$(wildcard $(1)*.c)): $(BUILD_DIR)/%.o: $(1)%.c $(FLAGS_STAMP) | $(BUILD_DIR)
	$$(CC) $$(ALL_CFLAGS) $$(DEPFLAGS) -c -o $$@ $$<
endef
# (the relay's main too: its folder may hold no other C file, src/core/ since
# the port to Rust)
$(foreach d,$(sort $(dir $(SRCS) $(RELAY_MAIN_SRC))),$(eval $(call module_dir_rule,$(d))))

# A source moved to another directory of src/ keeps its old path in build/*.d
# until it is rebuilt: the old path is not an error (-MP does the same for headers)
src/%.c: ;

$(BUILD_DIR)/icon_resources.c: icons/lookin.gresource.xml $(ICON_FILES) | $(BUILD_DIR)
	$(GLIB_COMPILE_RESOURCES) --sourcedir=icons --generate-source --target=$@ $<

$(BUILD_DIR)/icon_resources.o: $(BUILD_DIR)/icon_resources.c $(FLAGS_STAMP)
	$(CC) $(ALL_CFLAGS) -c -o $@ $<

# User guide bundled into the binary (src/chrome/user_guide.c, the Help tab): every
# page of docs/user-guide/ and the reference pages it links to. The resource
# list is generated, so a new page only needs its .md file.
GUIDE_FILES = $(sort $(wildcard docs/user-guide/*.md)) docs/keyboard.md docs/previews.md docs/configuration.md
# Translated pages (docs/l10n/<lang>/user-guide/), served as <lang>/user-guide/...
GUIDE_L10N_FILES = $(sort $(wildcard docs/l10n/*/user-guide/*.md))

$(BUILD_DIR)/guide.gresource.xml: $(GUIDE_FILES) $(GUIDE_L10N_FILES) Makefile | $(BUILD_DIR)
	@{ echo '<?xml version="1.0" encoding="UTF-8"?>'; \
	  echo '<gresources>'; \
	  echo '  <gresource prefix="/org/lookin/guide">'; \
	  for f in $(GUIDE_FILES:docs/%=%); do echo "    <file>$$f</file>"; done; \
	  echo '  </gresource>'; \
	  echo '  <gresource prefix="/org/lookin/guide-l10n">'; \
	  for f in $(GUIDE_L10N_FILES:docs/%=%); do echo "    <file alias=\"$${f#l10n/}\">$$f</file>"; done; \
	  echo '  </gresource>'; \
	  echo '</gresources>'; } > $@

$(BUILD_DIR)/guide_resources.c: $(BUILD_DIR)/guide.gresource.xml $(GUIDE_FILES) $(GUIDE_L10N_FILES)
	$(GLIB_COMPILE_RESOURCES) --sourcedir=docs --c-name guide --generate-source --target=$@ $<

$(BUILD_DIR)/guide_resources.o: $(BUILD_DIR)/guide_resources.c $(FLAGS_STAMP)
	$(CC) $(ALL_CFLAGS) -c -o $@ $<

# Themes of themes/ bundled into the binary (theme_store.c): one resource
# per .ini file, the list generated like the guide's.
THEME_FILES = $(sort $(wildcard themes/*.ini))

$(BUILD_DIR)/theme.gresource.xml: $(THEME_FILES) Makefile | $(BUILD_DIR)
	@{ echo '<?xml version="1.0" encoding="UTF-8"?>'; \
	  echo '<gresources>'; \
	  echo '  <gresource prefix="/org/lookin/themes">'; \
	  for f in $(THEME_FILES:themes/%=%); do echo "    <file>$$f</file>"; done; \
	  echo '  </gresource>'; \
	  echo '</gresources>'; } > $@

$(BUILD_DIR)/theme_resources.c: $(BUILD_DIR)/theme.gresource.xml $(THEME_FILES)
	$(GLIB_COMPILE_RESOURCES) --sourcedir=themes --c-name themes --generate-source --target=$@ $<

$(BUILD_DIR)/theme_resources.o: $(BUILD_DIR)/theme_resources.c $(FLAGS_STAMP)
	$(CC) $(ALL_CFLAGS) -c -o $@ $<

# The Jupyter bridge (data/jupyter/ipynb_bridge.py, run by src/jupyter/ipynb_tab.c
# as python3 -c <script>) bundled into the binary
JUPYTER_FILES = data/jupyter/ipynb_bridge.py

$(BUILD_DIR)/jupyter.gresource.xml: Makefile | $(BUILD_DIR)
	@{ echo '<?xml version="1.0" encoding="UTF-8"?>'; \
	  echo '<gresources>'; \
	  echo '  <gresource prefix="/org/lookin/jupyter">'; \
	  for f in $(JUPYTER_FILES:data/jupyter/%=%); do echo "    <file>$$f</file>"; done; \
	  echo '  </gresource>'; \
	  echo '</gresources>'; } > $@

$(BUILD_DIR)/jupyter_resources.c: $(BUILD_DIR)/jupyter.gresource.xml $(JUPYTER_FILES)
	$(GLIB_COMPILE_RESOURCES) --sourcedir=data/jupyter --c-name jupyter --generate-source --target=$@ $<

$(BUILD_DIR)/jupyter_resources.o: $(BUILD_DIR)/jupyter_resources.c $(FLAGS_STAMP)
	$(CC) $(ALL_CFLAGS) -c -o $@ $<

$(BUILD_DIR):
	mkdir -p $@

# Translations (src/core/i18n.h, po/): po/<lang>.po compiled to
# build/locale/<lang>/LC_MESSAGES/lookinfiles.mo, where ./lookinfiles finds
# them. Without msgfmt (gettext tools) the build goes on in English.
# Rust files are read as C: tr("...") and nc("context", "...") mark their strings (rust/lookin/src/gettext.rs).
# make pot rebuilds the template from the marked strings; make po-update merges
# it into every po/<lang>.po.
XGETTEXT ?= xgettext
MSGFMT ?= msgfmt
MSGMERGE ?= msgmerge
GETTEXT_DOMAIN = lookinfiles
PO_FILES = $(sort $(wildcard po/*.po))
LINGUAS = $(PO_FILES:po/%.po=%)
MO_FILES = $(LINGUAS:%=$(BUILD_DIR)/locale/%/LC_MESSAGES/$(GETTEXT_DOMAIN).mo)
HAVE_MSGFMT != command -v $(MSGFMT) >/dev/null 2>&1 && echo yes || echo no
XGETTEXT_FLAGS = --from-code=UTF-8 --language=C --add-comments=TRANSLATORS: \
	--keyword=_ --keyword=N_ --keyword=C_:1c,2 --keyword=NC_:1c,2 \
	--keyword=ngettext:1,2 --keyword=g_dngettext:2,3 --keyword=tr --keyword=tr_static --keyword=ctr_static:1c,2 --keyword=ctr:1c,2 --keyword=ntr:1,2 --keyword=nc:1c,2 \
	--keyword=action_button:2 --keyword=diff_bar_button:2 --keyword=canvas_float_button:2 --keyword=col --keyword=count_text:1,2 --keyword=counted:1,2 --keyword=field_label --keyword=format1 --keyword=gettext --keyword=gettext_of --keyword=label_text:2 --keyword=menu_button:2 --keyword=canvas_menu_item --keyword=pop_item:2 --keyword=section_title --keyword=tell --keyword=tr_cstr --keyword=trs \
	--package-name=$(TARGET) --package-version=$(VERSION) --msgid-bugs-address=https://github.com/80c01/lookinfiles/issues

ifeq ($(HAVE_MSGFMT),yes)
translations: $(MO_FILES)
else
translations:
	@[ -z "$(PO_FILES)" ] || echo "msgfmt not found (gettext): translations not built"
endif

$(BUILD_DIR)/locale/%/LC_MESSAGES/$(GETTEXT_DOMAIN).mo: po/%.po
	@mkdir -p $(dir $@)
	$(MSGFMT) --check -o $@ $<

pot:
	@echo "xgettext -> po/$(GETTEXT_DOMAIN).pot"
	@$(XGETTEXT) $(XGETTEXT_FLAGS) -o po/$(GETTEXT_DOMAIN).pot $(sort $(wildcard src/*.c src/*.h src/*/*.c src/*/*.h rust/lookin/src/*/*.rs))

po-update: pot
	@for po in $(PO_FILES); do echo "== $$po"; $(MSGMERGE) --update --backup=none $$po po/$(GETTEXT_DOMAIN).pot || exit 1; done

# Preview benchmark and coverage report (lookin::tools::preview_tool, docs/previews.md)
$(BUILD_DIR)/preview_tool: $(C_LIB) $(RUST_SRCS) $(FLAGS_STAMP) | $(BUILD_DIR)
	+@$(CARGO_ENV) $(CARGO) build $(CARGO_FLAGS) -p lookin --example preview_tool -q
	@cp $(CARGO_TARGET_DIR)/release/examples/preview_tool $@

# Alters the fixtures at random and gives them to the file readers, built with
# the overflow checks: FUZZ_SECONDS, FUZZ_JOBS, FUZZ_SEED; the inputs that end
# a reader go in $(BUILD_DIR)/fuzz.out (docs/testing.md)
FUZZ_SECONDS ?= 60
FUZZ_JOBS ?= $(shell nproc 2>/dev/null || echo 4)
FUZZ_SEED ?= $(shell date +%s)
fuzz: $(C_LIB) $(RUST_SRCS) $(FLAGS_STAMP) | $(BUILD_DIR)
	+@$(CARGO_ENV) CARGO_PROFILE_DEV_OPT_LEVEL=1 $(CARGO) build $(filter-out --release,$(CARGO_FLAGS)) -p lookin --example fuzz_tool -q
	@mkdir -p $(BUILD_DIR)/fuzz.out
	@$(CARGO_TARGET_DIR)/debug/examples/fuzz_tool run $(BUILD_DIR)/fuzz.out $(FUZZ_SECONDS) $(FUZZ_JOBS) $(FUZZ_SEED) tests/fixtures tests/ui/fixtures

# Times every structured preview on the fixtures and large generated files
bench-preview: $(BUILD_DIR)/preview_tool
	@sh tools/bench_preview.sh $(BUILD_DIR)/preview_tool

# Explorer and application benchmarks (docs/performance.md): make bench runs
# them all with the preview one; each fails when a result exceeds its budget
$(BUILD_DIR)/bench_tool: $(C_LIB) $(RUST_SRCS) $(FLAGS_STAMP) | $(BUILD_DIR)
	+@$(CARGO_ENV) $(CARGO) build $(CARGO_FLAGS) -p lookin --example bench_tool -q
	@cp $(CARGO_TARGET_DIR)/release/examples/bench_tool $@

# Listing and rows of a folder of 100 000 entries (BENCH_ENTRIES to change it)
bench-scan: $(BUILD_DIR)/bench_tool
	@$(BUILD_DIR)/bench_tool scan $(BUILD_DIR)/bench-scan $${BENCH_ENTRIES:-100000}

# Preview of a presentation full of photos (slide_render)
bench-slides: $(BUILD_DIR)/bench_tool
	@$(BUILD_DIR)/bench_tool slides

# Start-up, idle cost and browsing of the application under Xvfb
bench-app: $(TARGET)
	@sh tools/bench_app.sh ./$(TARGET)

bench:
	@status=0; for t in bench-scan bench-slides bench-preview bench-app; do \
		echo "== $$t"; $(MAKE) --no-print-directory $$t || status=1; done; exit $$status

# Share of files that end at the hex dump: make preview-coverage DIR=~/
preview-coverage: $(BUILD_DIR)/preview_tool
	@$(BUILD_DIR)/preview_tool coverage $${DIR:-$$HOME}

# The suites of browser tabs open stand-ins of the WebKit module
# (tests/web_engine_fake.c): the table, a table of another ABI, none
ifeq ($(HAVE_WEBKIT),yes)
WEB_ENGINE_FAKES = $(foreach f,ok abi none,$(BUILD_DIR)/tests/fake-webkit/$(f)/lookinfiles-webkit.so)
endif
$(BUILD_DIR)/tests/fake-webkit/%/lookinfiles-webkit.so: tests/web_engine_fake.c src/preview/web_engine_module.h src/preview/web_engine.h $(FLAGS_STAMP)
	@mkdir -p $(dir $@)
	$(CC) $(ALL_CFLAGS) -fPIC -shared -DFAKE_$* -o $@ $<

# The unit test binary (rust/lookin/tests/unit) only; T="suite ..." for
# some suites
unit: $(C_LIB) $(WEB_ENGINE_FAKES)
	+@$(CARGO_ENV) $(CARGO) test $(CARGO_FLAGS) -p lookin --test unit -q -- $(T)

# Every unit test: the suites and the #[cfg(test)] tests of the library;
# T="suite ..." for some suites
test: $(C_LIB) $(WEB_ENGINE_FAKES)
	+@$(CARGO_ENV) $(CARGO) test $(CARGO_FLAGS) -p lookin -q -- $(T)
	@echo "All tests passed."

# The unit tests with the memory accesses of the Rust code watched
# (AddressSanitizer; docs/testing.md), in a target folder of their own;
# T="suite ..." too. The C files are not watched: `make asan` does it
RUST_HOST = $(shell rustc -vV 2>/dev/null | sed -n 's/^host: //p')
test-asan: $(C_LIB) $(WEB_ENGINE_FAKES)
	+@$(CARGO_ENV) RUSTC_BOOTSTRAP=1 RUSTFLAGS=-Zsanitizer=address ASAN_OPTIONS=detect_leaks=0 \
		$(CARGO) test $(subst $(CARGO_TARGET_DIR),$(CARGO_TARGET_DIR)-asan,$(CARGO_FLAGS)) --target $(RUST_HOST) -p lookin -q -- $(T)

# The crates of rust/Cargo.lock: known vulnerabilities, licences, sources
# (rust/deny.toml; cargo install --locked cargo-deny)
deny:
	@cd rust && $(CARGO) deny --all-features check

# Full validation for agents: zero-warning build, unit tests, module layering,
# unsafe ratchet
check:
	@$(MAKE) --no-print-directory all > $(BUILD_DIR).log 2>&1; rc=$$?; cat $(BUILD_DIR).log; \
	if [ $$rc -ne 0 ]; then rm -f $(BUILD_DIR).log; echo "check: build failed"; exit 1; fi; \
	if grep -q "warning:" $(BUILD_DIR).log; then rm -f $(BUILD_DIR).log; echo "check: compiler warnings found"; exit 1; fi; \
	rm -f $(BUILD_DIR).log
	+@$(CARGO_ENV) $(CARGO) test $(CARGO_FLAGS) -p lookin --no-run > $(BUILD_DIR).log 2>&1; rc=$$?; \
	if [ $$rc -ne 0 ] || grep -q "^warning:" $(BUILD_DIR).log; then cat $(BUILD_DIR).log; rm -f $(BUILD_DIR).log; \
	echo "check: the tests do not build without warnings"; exit 1; fi; rm -f $(BUILD_DIR).log
	+@$(MAKE) --no-print-directory fmt-check clippy
	@$(MAKE) --no-print-directory test
	@sh tools/check_layers.sh
	@python3 tools/unsafe_ratchet.py
	@python3 tools/check_tr_keywords.py

# The Rust code in the style of rust/rustfmt.toml
# (cargo fmt does not see the unit test suites, which build.rs finds)
RUSTFMT_ALL = { $(CARGO) fmt --manifest-path rust/Cargo.toml --all $(1) && \
	find rust/lookin/tests/unit -name '*.rs' | xargs -P 8 -n 40 rustfmt --edition 2021 --config-path rust $(1); }
fmt:
	@$(call RUSTFMT_ALL,)
fmt-check:
	@if $(CARGO) fmt --version >/dev/null 2>&1; then \
	$(call RUSTFMT_ALL,--check) > $(BUILD_DIR).fmt 2>&1 || { \
	head -40 $(BUILD_DIR).fmt; rm -f $(BUILD_DIR).fmt; echo "check: run make fmt"; exit 1; }; rm -f $(BUILD_DIR).fmt; echo "Format OK."; \
	else echo "fmt: rustfmt not installed, skipped (rustup component add rustfmt, or the rustfmt package)"; fi

# The lints of clippy (their list: rust/Cargo.toml), any one an error
clippy:
	+@if $(CARGO) clippy --version >/dev/null 2>&1; then \
	$(CARGO_ENV) $(CARGO) clippy $(filter-out --release,$(CARGO_FLAGS)) --workspace --all-targets -q -- -D warnings && echo "Clippy OK."; \
	else echo "clippy: not installed, skipped (rustup component add clippy, or the rust-clippy package)"; fi

# Rewrites tools/unsafe_baseline.tsv once the unsafe code went down (docs/rust.md)
unsafe-baseline:
	@python3 tools/unsafe_ratchet.py update

# Fast headless UI smoke test (about a second; needs Xvfb, xdotool)
ui-test: $(TARGET)
	@sh tests/ui/smoke.sh ./$(TARGET)

# Full screenshot scenario (needs Xvfb, xdotool, ImageMagick). Screenshots go to
# build/ui/shots; set UI_BASELINE=<dir of shots> to compare with a reference run.
ui-shots: $(TARGET)
	@sh tests/ui/run_ui_test.sh ./$(TARGET)

# Instrumented build (AddressSanitizer + UBSan) in build-asan/: a crash or a
# memory error prints its stack. Run build-asan/lookinfiles and keep its output.
ASAN_DIR = build-asan
asan:
	@$(MAKE) --no-print-directory BUILD_DIR=$(ASAN_DIR) TARGET=$(ASAN_DIR)/lookinfiles$(EXE) \
		CFLAGS="-O1 -g -fsanitize=address,undefined -fno-omit-frame-pointer" $(ASAN_DIR)/lookinfiles$(EXE) \
		$(if $(WEBKIT_MODULE),$(ASAN_DIR)/lookinfiles-webkit.so)

clean:
	rm -rf $(TARGET) lookinfiles lookinfiles.exe lookinfiles-relay.exe $(BUILD_DIR) $(ASAN_DIR)

# Installation (make install PREFIX=/usr DESTDIR=pkgroot for packages):
# the binary, its desktop entry, AppStream metainfo and icon (data/)
APP_ID = io.github._80c01.LookinFiles
BINDIR = $(PREFIX)/bin
INSTALLED_DATA = applications/$(APP_ID).desktop metainfo/$(APP_ID).metainfo.xml icons/hicolor/scalable/apps/$(APP_ID).svg icons/hicolor/256x256/apps/$(APP_ID).png

install: $(TARGET) $(WEBKIT_MODULE) translations
	install -Dm755 $(TARGET) $(DESTDIR)$(BINDIR)/$(TARGET)
	$(if $(WEBKIT_MODULE),install -Dm755 $(WEBKIT_MODULE) $(DESTDIR)$(MODULEDIR)/lookinfiles-webkit.so)
	@for mo in $(wildcard $(MO_FILES)); do \
	  lang=$${mo#$(BUILD_DIR)/locale/}; lang=$${lang%%/*}; \
	  echo install -Dm644 $$mo $(DESTDIR)$(LOCALEDIR)/$$lang/LC_MESSAGES/$(GETTEXT_DOMAIN).mo; \
	  install -Dm644 $$mo $(DESTDIR)$(LOCALEDIR)/$$lang/LC_MESSAGES/$(GETTEXT_DOMAIN).mo || exit 1; \
	done
	install -Dm644 data/$(APP_ID).desktop $(DESTDIR)$(DATADIR)/applications/$(APP_ID).desktop
	install -Dm644 data/$(APP_ID).metainfo.xml $(DESTDIR)$(DATADIR)/metainfo/$(APP_ID).metainfo.xml
	install -Dm644 data/icons/hicolor/scalable/apps/$(APP_ID).svg $(DESTDIR)$(DATADIR)/icons/hicolor/scalable/apps/$(APP_ID).svg
	install -Dm644 data/icons/hicolor/256x256/apps/$(APP_ID).png $(DESTDIR)$(DATADIR)/icons/hicolor/256x256/apps/$(APP_ID).png

# Source archive of the last commit (uncommitted changes are left out), with
# the crates of rust/Cargo.lock in rust/vendor and a .cargo/config.toml taking
# them from there: the packages build it with no network (cargo downloads
# the crates here, once)
DIST = $(TARGET)-$(VERSION)
DIST_TREE = $(abspath $(BUILD_DIR))/dist/$(DIST)
dist:
	rm -rf $(abspath $(BUILD_DIR))/dist && mkdir -p $(abspath $(BUILD_DIR))/dist
	git archive --format=tar --prefix=$(DIST)/ HEAD | tar -x -C $(abspath $(BUILD_DIR))/dist
	+$(CARGO) vendor --locked --versioned-dirs --manifest-path $(DIST_TREE)/rust/Cargo.toml $(DIST_TREE)/rust/vendor > /dev/null
	mkdir -p $(DIST_TREE)/.cargo
	printf '%s\n' '# The crates of rust/ come from rust/vendor (make dist): no network needed' \
	  '[source.crates-io]' 'replace-with = "vendored-sources"' '' \
	  '[source.vendored-sources]' 'directory = "rust/vendor"' > $(DIST_TREE)/.cargo/config.toml
	tar -czf $(DIST).tar.gz -C $(abspath $(BUILD_DIR))/dist $(DIST)
	rm -rf $(abspath $(BUILD_DIR))/dist
	@echo "Created $(DIST).tar.gz"

# Package shortcuts (packaging/): builds a .deb or AppImage in build/
deb:
	@sh packaging/debian/build_deb.sh build

appimage:
	@sh packaging/appimage/build_appimage.sh build

windows-zip:
	@WEBVIEW2_DIR=$(WEBVIEW2_DIR) sh packaging/windows/build_windows_zip.sh build

# A single .exe holding the whole portable zip (packaging/windows/launcher.c)
windows-exe:
	@bash packaging/windows/build_windows_exe.sh build

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/$(TARGET) $(INSTALLED_DATA:%=$(DESTDIR)$(DATADIR)/%)
	rm -f $(DESTDIR)$(MODULEDIR)/lookinfiles-webkit.so
	rm -f $(LINGUAS:%=$(DESTDIR)$(LOCALEDIR)/%/LC_MESSAGES/$(GETTEXT_DOMAIN).mo)

-include $(DEPS) $(BUILD_DIR)/ssh_relay_main.d

.PHONY: all translations pot po-update asan deps clean dist install uninstall test unit test-asan deny check fmt fmt-check clippy fuzz unsafe-baseline ui-test ui-shots bench bench-scan bench-slides bench-app bench-preview preview-coverage deb appimage windows-zip windows-exe
