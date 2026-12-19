#!/usr/bin/env python3
"""Checks that the lines a change touches are formatted, without reformatting the rest of the files they're in.

Usage:
    python3 scripts/fmt_changed.py [--base REF] [--fix]

    --base REF  compare with REF instead of the point where the current branch left origin/main
    --fix       format the touched lines in place

It formats each changed file in memory and compares the result with the file as it is. A difference that covers a
line the change added or edited is reported (or, with --fix, written); differences elsewhere in the file are left
alone, so formatting reaches the rest of a file only as its lines are edited. A new file is checked whole.

Rust files are formatted by rustfmt with the root rustfmt.toml. vendor/ keeps its own style and is skipped.
"""

import argparse
import difflib
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKIP_PREFIXES = ("vendor/",)


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def default_base():
    for ref in ("origin/main", "main"):
        try:
            return git("merge-base", ref, "HEAD").strip()
        except subprocess.CalledProcessError:
            continue
    sys.exit("fmt_changed: no origin/main or main to compare with; pass --base REF")


def rustfmt(path, text):
    out = subprocess.run(["rustfmt", "--emit", "stdout"], cwd=ROOT, input=text, capture_output=True, text=True)
    if out.returncode != 0:
        raise ValueError(out.stderr.strip() or "rustfmt failed")
    return out.stdout


# Extension -> (program it needs, how to format a file's text).
FORMATTERS = {
    ".rs": ("rustfmt", rustfmt),
}


def changed_files(base):
    files = set(git("diff", "--name-only", "--no-renames", "--diff-filter=d", base).split())
    new = set(git("ls-files", "--others", "--exclude-standard").split())
    return sorted(files | new), new


def touched_lines(base, path):
    """The 1-based line numbers the change added or edited in `path`."""
    lines = set()
    for line in git("diff", "-U0", "--no-renames", base, "--", path).splitlines():
        if not line.startswith("@@"):
            continue
        # @@ -a,b +c,d @@: d lines from line c are new (d defaults to 1).
        new = line.split("+", 1)[1].split(" ", 1)[0]
        start, _, count = new.partition(",")
        start, count = int(start), int(count) if count else 1
        lines.update(range(start, start + count))
    return lines


def hunks(before, after, touched):
    """The differences between `before` and `after` (lists of lines) that cover a touched line (1-based)."""
    out = []
    matcher = difflib.SequenceMatcher(None, before, after, autojunk=False)
    for tag, i1, i2, j1, j2 in matcher.get_opcodes():
        if tag == "equal":
            continue
        # An insertion covers no line of its own; it belongs to the lines on either side of it.
        span = range(i1 + 1, i2 + 1) if i2 > i1 else range(i1, i1 + 2)
        if any(n in touched for n in span):
            out.append((i1, i2, j1, j2))
    return out


def apply(before, after, picked):
    result = []
    at = 0
    for i1, i2, j1, j2 in picked:
        result.extend(before[at:i1])
        result.extend(after[j1:j2])
        at = i2
    result.extend(before[at:])
    return result


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--base", help="compare with this commit (default: where the branch left origin/main)")
    ap.add_argument("--fix", action="store_true", help="format the touched lines in place")
    args = ap.parse_args()

    base = args.base or default_base()
    files, new = changed_files(base)
    bad = 0
    missing = set()
    for f in files:
        if f.startswith(SKIP_PREFIXES):
            continue
        formatter = FORMATTERS.get(Path(f).suffix)
        if formatter is None:
            continue
        program, fmt = formatter
        if shutil.which(program) is None:
            missing.add(program)
            continue
        path = ROOT / f
        text = path.read_text()
        try:
            formatted = fmt(f, text)
        except ValueError as e:
            print(f"{f}: couldn't format it:\n{e}", file=sys.stderr)
            bad += 1
            continue
        if formatted == text:
            continue
        before = text.splitlines(keepends=True)
        after = formatted.splitlines(keepends=True)
        touched = set(range(1, len(before) + 1)) if f in new else touched_lines(base, f)
        picked = hunks(before, after, touched)
        if not picked:
            continue
        if args.fix:
            path.write_text("".join(apply(before, after, picked)))
            print(f"formatted {f}")
            continue
        bad += 1
        for i1, i2, j1, j2 in picked:
            print(f"{f}:{i1 + 1}: not formatted")
            sys.stdout.writelines("  -" + l for l in before[i1:i2])
            sys.stdout.writelines("  +" + l for l in after[j1:j2])
            if after[j1:j2] and not after[j2 - 1].endswith("\n"):
                print()
    if missing:
        print(f"fmt_changed: {', '.join(sorted(missing))} isn't installed, so those files weren't checked",
              file=sys.stderr)
    if bad:
        print(f"\n{bad} file(s) have touched lines that aren't formatted; scripts/fmt_changed.py --fix formats them.",
              file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
