# Packaging Guide

This guide documents the recipes and procedures for building distributable packages of LookinFiles across Linux distributions and universal formats.

All packaging recipes and scripts reside in the `packaging/` directory.

Every target builds with Rust 1.83 or newer (`cargo`, see
[rust.md](rust.md)) besides the C compiler: `rust` / `cargo` in the
recipes, the `rust-stable` SDK extension in the Flatpak manifest,
`mingw-w64-ucrt-x86_64-rust` on Windows. The crates are pinned by
`rust/Cargo.lock` (`cargo --locked`) and are not in git: `make dist` puts
them in the source tarball (`rust/vendor` and `.cargo/config.toml`), so a
recipe building from it needs no network for them (the CI builds the Arch
and Fedora packages that way; Fedora's `Source0` must be that tarball, not
GitHub's tag archive). The Flatpak builds from the tree: its manifest lists
the crates in `packaging/flatpak/cargo-sources.json`, made from the lock
file by `tools/flatpak_cargo_sources.py` (run it when `rust/Cargo.lock`
changes).

---

## Overview of Targets

| Target | Recipe / Location | Build Tool | Output |
| :--- | :--- | :--- | :--- |
| **Arch Linux** | `packaging/arch/PKGBUILD` | `makepkg` | `.pkg.tar.zst` |
| **Fedora** | `packaging/fedora/lookinfiles.spec` | `rpmbuild` | `.rpm` |
| **Debian / Ubuntu** | `packaging/debian/` | `dpkg-buildpackage` or `build_deb.sh` | `.deb` |
| **Flatpak** | `packaging/flatpak/io.github._80c01.LookinFiles.yml` | `flatpak-builder` | Flatpak bundle / Flathub |
| **AppImage** | `packaging/appimage/build_appimage.sh` | `linuxdeploy` + `linuxdeploy-plugin-gtk` | `.AppImage` |
| **Windows** | `packaging/windows/` | MSYS2 UCRT64 (`make windows-zip` / `windows-exe`) | `.zip` / portable `.exe` |

---

## 1. Arch Linux (PKGBUILD)

The `PKGBUILD` file is ready for the Arch User Repository (AUR) or local compilation with `makepkg`.

### Building locally:
```bash
cd packaging/arch
makepkg -si
```

### Dependencies:
- **Runtime**: `gtk4`, `vte4`, `gtksourceview5`, `poppler-glib`, `sqlite`, `webkitgtk-6.0`, `libarchive`, `libjpeg-turbo`, `libwebp`, `gst-plugins-base`
- WebKitGTK is used by the module `/usr/lib/lookinfiles/lookinfiles-webkit.so`
  (`make install` puts it there), opened at the first browser tab: without
  WebKitGTK installed the program still starts, browser tabs say they cannot
  load it. Every package must ship that file, but the AppImage: WebKitGTK
  starts programs of the system's own folder, which must be of its exact
  version, so the AppImage has no browser tabs and says so.
- **Optional**: the OpenSSH client (`ssh`, with its `sftp` subsystem on
  the remote side) for remote machines; `sshfs` is no longer used.

---

## 2. Fedora / RHEL (RPM Spec)

The RPM spec file `packaging/fedora/lookinfiles.spec` follows Fedora Packaging Guidelines.

### Building locally:
```bash
# Prepare rpmbuild directory tree
rpmdev-setuptree

# Copy sources and spec
make dist
cp lookinfiles-*.tar.gz ~/rpmbuild/SOURCES/
cp packaging/fedora/lookinfiles.spec ~/rpmbuild/SPECS/

# Build binary and source RPM
rpmbuild -ba ~/rpmbuild/SPECS/lookinfiles.spec
```

The spec runs `desktop-file-validate` and `appstream-util validate-relax` during the `%check` step.

---

## 3. Flatpak (Flathub)

LookinFiles uses the GNOME runtime (`org.gnome.Platform//47` and `org.gnome.Sdk//47`).

### Building locally:
```bash
# Install Flatpak builder and GNOME 47 SDK
flatpak install flathub org.gnome.Platform//47 org.gnome.Sdk//47 \
    org.freedesktop.Sdk.Extension.rust-stable//24.08
sudo apt install flatpak-builder  # or your distro package manager

# Build and install locally
flatpak-builder --user --install --force-clean build-flatpak packaging/flatpak/io.github._80c01.LookinFiles.yml

# Run
flatpak run io.github._80c01.LookinFiles
```

### Flathub submission:
The manifest is structured to be published directly to [Flathub](https://flathub.org).

---

## 4. Debian / Ubuntu (.deb)

LookinFiles supports both standard `dpkg-buildpackage` and a standalone script `build_deb.sh`.

### Quick build with `build_deb.sh`:
```bash
./packaging/debian/build_deb.sh
# Creates build/lookinfiles_<version>-1_<arch>.deb
```
Its dependencies come from `dpkg-shlibdeps`: the package installs on the
release it was built on and later ones that have the same libraries (Ubuntu
24.04 in the CI; its `libjpeg.so.8` is not in Debian).

### Standard Debian build (`dpkg-buildpackage`):
```bash
ln -s packaging/debian debian
dpkg-buildpackage -us -uc -b
rm debian
```

---

## 5. AppImage

The AppImage is bundled using `linuxdeploy` and `linuxdeploy-plugin-gtk`, in
fixed versions checked by their SHA-256 (at the top of the downloads in
`build_appimage.sh`: change both to update one).

### Building locally:
```bash
./packaging/appimage/build_appimage.sh
# Outputs: build/LookinFiles-x86_64.AppImage
```

---

## 6. Windows (MSYS2 UCRT64)

See `packaging/windows/README.md` for prerequisites and build commands
(`make windows-zip` and `make windows-exe`).

- When built with `libssh` (`mingw-w64-ucrt-x86_64-libssh`, optional, enables
  one shared SSH connection per remote machine instead of spawning `ssh.exe`
  per command), `make` produces both `lookinfiles.exe` (`-mwindows`) and
  `lookinfiles-relay.exe` (`-mconsole`, placed next to `lookinfiles.exe` so
  remote terminals inside ConPTY get a console handle). `build_windows_zip.sh`
  bundles both executables together with their runtime DLLs (collected
  recursively via `ldd` / `ntldd`), including for libssh:
  - `libssh.dll` (libssh)
  - `libcrypto-3-x64.dll` (its OpenSSL crypto library in MSYS2 UCRT64)
  - `zlib1.dll` (zlib compression)

---

## Debug information

The `.deb`, the AppImage and the Windows packages hold the programs without
their debug information (about 200 MB each); `packaging/split_debug.sh` puts
it in a `.debug.tar.gz` beside the package (Arch and Fedora make their own
debug packages). To read a crash: extract it next to the program, then `gdb`
finds it.

---

## Continuous Integration & Release Automation

A GitHub Actions workflow (`.github/workflows/packages.yml`) builds all targets on release tags (`v*`) and attaches the resulting packages to the release. It does not run on pushes or pull requests: to build the packages at another time, start it by hand (Actions > Packages > Run workflow).
