#!/usr/bin/env python3
"""Check release versions, or copy release-plz's server version to the extension."""

import argparse
import json
from pathlib import Path
import re
import tomllib


def section(text, version):
    """The start and end of a version in a changelog, or None."""
    found = re.search(rf"^## \[?{re.escape(version)}\]?(?:\s|\(|$).*?(?=^## |\Z)", text, re.M | re.S)
    return found and found.span()


def synchronize(root: Path, *, write=False, changelog=False, tag=None):
    version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError(f"Expected a stable release version, got {version}")
    lock = tomllib.loads((root / "Cargo.lock").read_text())
    server = next(package for package in lock["package"] if package["name"] == "tex-ls")
    if server["version"] != version:
        raise ValueError("Cargo.toml and Cargo.lock versions differ")
    if tag is not None and tag != f"v{version}":
        raise ValueError(f"Release tag {tag} does not match server {version}")

    extension = root / "editors/vscode"
    manifest_path = extension / "package.json"
    manifest = json.loads(manifest_path.read_text())
    if write:
        manifest["version"] = manifest["texLsServerVersion"] = version
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    elif any(value != version for value in [manifest["version"], manifest["texLsServerVersion"]]):
        raise ValueError("Server and extension versions must match; run "
                         "python3 scripts/sync_release_versions.py --write")

    if changelog:
        source = (root / "CHANGELOG.md").read_text()
        place = section(source, version)
        if place is None:
            raise ValueError(f"Server changelog has no entry for {version}")
        entry = source[slice(*place)].strip()
        path = extension / "CHANGELOG.md"
        previous = path.read_text()
        existing = section(previous, version)
        if existing:
            start, end = existing
            updated = previous[:start] + entry + "\n\n" + previous[end:]
        else:
            start = re.search(r"^## ", previous, re.M)
            offset = start.start() if start else len(previous)
            updated = previous[:offset].rstrip() + "\n\n" + entry + "\n\n" + previous[offset:]
        if write:
            path.write_text(updated.rstrip() + "\n")
        elif updated.rstrip() != previous.rstrip():
            raise ValueError("Extension release notes differ from server release notes")
    return version


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--changelog", action="store_true")
    parser.add_argument("--tag")
    args = parser.parse_args()
    try:
        version = synchronize(Path(__file__).resolve().parent.parent, **vars(args))
    except (ValueError, KeyError, StopIteration) as error:
        parser.exit(1, f"Release metadata error: {error}\n")
    print(f"Server and extension versions agree: {version}")
