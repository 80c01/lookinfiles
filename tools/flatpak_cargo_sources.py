#!/usr/bin/env python3
"""The crates of rust/Cargo.lock as Flatpak sources (docs/rust.md, Crates).

flatpak-builder builds without network: the manifest lists every crate as an
archive of static.crates.io with the checksum of the lock file, unpacked
into cargo/vendor/<name>-<version> under the build folder, and a cargo
config ($CARGO_HOME/config.toml, CARGO_HOME being the build folder's cargo/)
takes the crates from there.

usage: tools/flatpak_cargo_sources.py
writes packaging/flatpak/cargo-sources.json; run it when the lock file
changes, and commit both.
"""
import json
import os
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOCK = os.path.join(ROOT, "rust", "Cargo.lock")
OUT = os.path.join(ROOT, "packaging", "flatpak", "cargo-sources.json")
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"

CONFIG = """[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "cargo/vendor"
"""


def main():
    with open(LOCK, "rb") as f:
        lock = tomllib.load(f)
    sources = []
    for pkg in lock.get("package", []):
        source = pkg.get("source")
        if source is None:
            continue  # a crate of the workspace
        if source != REGISTRY or "checksum" not in pkg:
            sys.exit(f"{pkg['name']}: only crates.io crates are handled ({source})")
        name, version, checksum = pkg["name"], pkg["version"], pkg["checksum"]
        dest = f"cargo/vendor/{name}-{version}"
        sources.append({
            "type": "archive",
            "archive-type": "tar-gzip",
            "url": f"https://static.crates.io/crates/{name}/{name}-{version}.crate",
            "sha256": checksum,
            "dest": dest,
        })
        sources.append({
            "type": "inline",
            "contents": json.dumps({"package": checksum, "files": {}}),
            "dest": dest,
            "dest-filename": ".cargo-checksum.json",
        })
    sources.append({"type": "inline", "contents": CONFIG, "dest": "cargo", "dest-filename": "config.toml"})
    with open(OUT, "w") as f:
        json.dump(sources, f, indent=2)
        f.write("\n")
    print(f"{OUT}: {(len(sources) - 1) // 2} crates")


if __name__ == "__main__":
    main()
