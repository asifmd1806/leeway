#!/usr/bin/env python3
"""Works out what a change touches, so the pre-PR check runs only what that change can break.

Usage:
    python3 scripts/pr_scope.py [--base REF] [--full] [--github-output FILE]

It compares the working tree (committed, staged, unstaged and new files) with REF, by default the point where the
current branch left origin/main, and prints one KEY=VALUE line per answer:

    full        true when everything runs: the root Cargo.toml or Cargo.lock, the toolchain, cargo's settings, the
                workflows or the check itself changed, or a file outside every known place did
    ui          true when the front end in apps/desktop/ui changed
    rust        true when any Rust package changed (directly or through a package it depends on)
    test        the default-member packages whose tests to run, space-separated (`cargo test` runs these)
    desktop     true when the desktop app (apps/desktop) is affected, so `cargo test -p leeway-desktop` runs
    deps        true when a Cargo.toml, a build script or Cargo.lock changed, so the static Linux CLI is built
    bundle      true when the app's packaging (tauri config, icons, capabilities, Info.plist) or its dependencies
                changed, so the installers are built

With --github-output the same lines are appended to that file, for a GitHub Actions job's outputs.
"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Changes here run everything.
FULL_FILES = {"Cargo.toml", "Cargo.lock", "rust-toolchain", "rust-toolchain.toml"}
FULL_PREFIXES = (".cargo/", ".github/workflows/", "scripts/pr-check.sh", "scripts/pr_scope.py")

# Changes here run nothing beyond the front end check (they don't reach any build).
DOC_FILES = {"README.md", "LICENSE", "NOTICE", ".gitignore", ".github/pull_request_template.md"}
DOC_PREFIXES = ("docs/",)

UI_PREFIX = "apps/desktop/ui/"
DESKTOP_PACKAGING = ("apps/desktop/tauri", "apps/desktop/Info.plist", "apps/desktop/icons/",
                     "apps/desktop/capabilities/", "apps/desktop/Cargo.toml", "apps/desktop/build.rs")

# Folders outside the workspace that a package builds from.
EXTRA_SOURCES = {"vendor/cutlass/": "leeway-studio"}


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def changed_files(base):
    files = set()
    files.update(git("diff", "--name-only", "--no-renames", base).split())
    files.update(git("ls-files", "--others", "--exclude-standard").split())
    return sorted(f for f in files if f)


def default_base():
    for ref in ("origin/main", "main"):
        try:
            return git("merge-base", ref, "HEAD").strip()
        except subprocess.CalledProcessError:
            continue
    sys.exit("pr_scope: no origin/main or main to compare with; pass --base REF")


def workspace():
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=ROOT, check=True, capture_output=True, text=True).stdout)
    root = Path(meta["workspace_root"])
    by_id = {p["id"]: p for p in meta["packages"]}
    names = {p["name"] for p in meta["packages"]}
    dirs = {}
    deps = {}
    for p in meta["packages"]:
        rel = Path(p["manifest_path"]).parent.relative_to(root).as_posix()
        dirs[rel + "/"] = p["name"]
        deps[p["name"]] = {d["name"] for d in p["dependencies"] if d["name"] in names}
    default = {by_id[i]["name"] for i in meta.get("workspace_default_members", [])}
    return dirs, deps, default


def owner(path, dirs):
    best = None
    for d, name in dirs.items():
        if path.startswith(d) and (best is None or len(d) > len(best[0])):
            best = (d, name)
    if best:
        return best[1]
    for d, name in EXTRA_SOURCES.items():
        if path.startswith(d):
            return name
    return None


def with_dependents(changed, deps):
    out = set(changed)
    grew = True
    while grew:
        grew = False
        for pkg, uses in deps.items():
            if pkg not in out and uses & out:
                out.add(pkg)
                grew = True
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--base", help="compare with this commit (default: where the branch left origin/main)")
    ap.add_argument("--full", action="store_true", help="run everything")
    ap.add_argument("--github-output", help="also append the answers to this file")
    args = ap.parse_args()

    dirs, deps, default = workspace()
    files = [] if args.full else changed_files(args.base or default_base())

    full = args.full
    ui = False
    deps_changed = False
    bundle = False
    touched = set()
    for f in files:
        name = f.rsplit("/", 1)[-1]
        if f in FULL_FILES or f.startswith(FULL_PREFIXES):
            full = True
        elif f in DOC_FILES or f.startswith(DOC_PREFIXES):
            continue
        elif f.startswith(UI_PREFIX):
            ui = True
        else:
            pkg = owner(f, dirs)
            if pkg is None:
                full = True
                continue
            touched.add(pkg)
            if name in ("Cargo.toml", "build.rs"):
                deps_changed = True
            if f.startswith(DESKTOP_PACKAGING):
                bundle = True

    if full:
        affected = set(deps)
        ui = deps_changed = bundle = True
    else:
        affected = with_dependents(touched, deps)
        if deps_changed:
            bundle = True

    answers = {
        "full": str(full).lower(),
        "ui": str(ui).lower(),
        "rust": str(bool(affected)).lower(),
        "test": " ".join(sorted(affected & default)),
        "desktop": str("leeway-desktop" in affected).lower(),
        "deps": str(deps_changed).lower(),
        "bundle": str(bundle).lower(),
    }
    lines = [f"{k}={v}" for k, v in answers.items()]
    print("\n".join(lines))
    if args.github_output:
        with open(args.github_output, "a", encoding="utf-8") as out:
            out.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
