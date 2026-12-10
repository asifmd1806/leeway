#!/usr/bin/env python3
"""The dev workbench's tool and panels, in one file using only Python's standard library (and git).

Tool (the model's arguments arrive as JSON on stdin):
  run-tests       run the project's tests, keep the result for the Tests panel, and report counts and failures

Panels (print JSON for the app's right-hand panel):
  panel-changes   files changed in the working folder's git repository, with their diffs
  panel-tests     the latest test runs of this session

Test runs are kept in the session's folder ($LEEWAY_SESSION/workbench/dev/tests.json).
"""

import json
import os
import re
import shutil
import subprocess
import sys
import time

MAX_RUNS = 10
MAX_DIFF = 6000  # characters of one file's diff shown in the panel
MAX_FILES = 200


def state_dir():
    s = os.environ.get("LEEWAY_SESSION")
    return os.path.join(s, "workbench", "dev") if s else None


def load_runs():
    d = state_dir()
    if not d:
        return []
    try:
        with open(os.path.join(d, "tests.json"), encoding="utf-8") as f:
            return json.load(f).get("runs", [])
    except (OSError, ValueError):
        return []


def save_runs(runs):
    d = state_dir()
    if not d:
        return
    os.makedirs(d, exist_ok=True)
    p = os.path.join(d, "tests.json")
    tmp = f"{p}.{os.getpid()}.tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump({"runs": runs[-MAX_RUNS:]}, f, indent=1)
    os.replace(tmp, p)


# ---- finding and running the tests --------------------------------------------------------------------------------


def detect():
    """The usual test command for the project in the working folder, or None."""
    if os.path.isfile("Cargo.toml"):
        return "cargo test"
    if os.path.isfile("package.json"):
        try:
            with open("package.json", encoding="utf-8") as f:
                if json.load(f).get("scripts", {}).get("test"):
                    return "npm test --silent"
        except (OSError, ValueError):
            pass
    if os.path.isfile("go.mod"):
        return "go test ./..."
    if any(os.path.isfile(f) for f in ("pytest.ini", "pyproject.toml", "setup.cfg", "tox.ini")) or os.path.isdir("tests"):
        if any(n.endswith(".py") for _, _, fs in os.walk("tests") for n in fs) or os.path.isfile("pytest.ini"):
            return f"{'python3' if shutil.which('python3') else 'python'} -m pytest -q"
    if os.path.isfile("Makefile"):
        with open("Makefile", encoding="utf-8", errors="replace") as f:
            if re.search(r"^test\s*:", f.read(), re.M):
                return "make test"
    return None


def count(text):
    """(passed, failed, failures) read from the output of the common test runners."""
    passed = failed = 0
    found = False
    for m in re.finditer(r"test result: \w+\. (\d+) passed; (\d+) failed", text):  # cargo
        passed += int(m.group(1))
        failed += int(m.group(2))
        found = True
    if not found:
        m = re.search(r"Tests:\s+(?:(\d+) failed, )?(?:\d+ skipped, )?(?:\d+ todo, )?(\d+) passed", text)  # jest
        if m:
            failed, passed, found = int(m.group(1) or 0), int(m.group(2)), True
    if not found:
        tail = text[-3000:]
        p = re.findall(r"(\d+) passed", tail)
        f = re.findall(r"(\d+) failed", tail)
        if p or f:  # pytest
            passed, failed, found = int(p[-1]) if p else 0, int(f[-1]) if f else 0, True
    if not found and re.search(r"^(ok|FAIL|---)\s", text, re.M):  # go
        passed = len(re.findall(r"^--- PASS", text, re.M)) or len(re.findall(r"^ok\s", text, re.M))
        failed = len(re.findall(r"^--- FAIL", text, re.M)) or len(re.findall(r"^FAIL\s", text, re.M))
        found = True
    failures = []
    pats = [r"^test (\S+) \.\.\. FAILED", r"^FAILED (\S+)", r"^--- FAIL: (\S+)", r"^\s+[✕×] (.+?)(?: \(\d+ ?m?s\))?$"]
    for pat in pats:
        for m in re.finditer(pat, text, re.M):
            name = m.group(1).strip()
            if name not in failures:
                failures.append(name)
    return (passed if found else None), (failed if found else None), failures[:50]


def tool_run_tests(args):
    command = (args.get("command") or "").strip() or detect()
    if not command:
        return 1, ("I couldn't tell how this project runs its tests (no Cargo.toml, package.json test script, go.mod, "
                   "pytest setup or Makefile test target here). Pass the command to run as \"command\".")
    timeout = max(10, min(int(args.get("timeout_s") or 600), 3600))
    started = time.time()
    try:
        r = subprocess.run(command, shell=True, capture_output=True, text=True, errors="replace", timeout=timeout)
        out, code, timed_out = (r.stdout or "") + (r.stderr or ""), r.returncode, False
    except subprocess.TimeoutExpired as e:
        out = ((e.stdout or b"").decode("utf-8", "replace") if isinstance(e.stdout, bytes) else (e.stdout or ""))
        code, timed_out = -1, True
    duration = time.time() - started
    passed, failed, failures = count(out)
    d = state_dir()
    log = None
    if d:
        os.makedirs(d, exist_ok=True)
        log = os.path.join(d, f"test-{int(started)}.log")
        with open(log, "w", encoding="utf-8") as f:
            f.write(out)
    ok = code == 0 and not timed_out
    run = {"command": command, "cwd": os.getcwd(), "exit": code, "ok": ok, "timed_out": timed_out, "started": started,
           "duration": round(duration, 1), "passed": passed, "failed": failed, "failures": failures,
           "tail": "\n".join(out.rstrip().splitlines()[-60:]), "log": log}
    save_runs(load_runs() + [run])
    head = f"$ {command}\n" + ("timed out after %ds" % timeout if timed_out else f"exit {code} in {duration:.1f}s")
    if passed is not None:
        head += f"; {passed} passed, {failed} failed"
    if failures:
        head += "\nfailing: " + ", ".join(failures)
    body = out if len(out) <= 12000 else out[:3000] + f"\n…[{len(out) - 9000} characters cut; full output: {log}]…\n" + out[-6000:]
    return (0 if ok else 1), f"{head}\n\n{body.rstrip()}"


# ---- panels -------------------------------------------------------------------------------------------------------


def git(*args):
    r = subprocess.run(["git", "-c", "core.quotepath=off", *args], capture_output=True, text=True, errors="replace")
    if r.returncode != 0:
        raise RuntimeError(r.stderr.strip() or f"git {args[0]} failed")
    return r.stdout


STATUS = {"M": "changed", "A": "added", "D": "deleted", "R": "renamed", "C": "copied", "U": "conflict", "?": "new"}


def panel_changes():
    if not shutil.which("git"):
        return {"items": [], "empty": "git isn't installed, so changes can't be shown."}
    try:
        git("rev-parse", "--is-inside-work-tree")
    except RuntimeError:
        return {"items": [], "empty": "The working folder isn't in a git repository."}
    try:
        branch = git("branch", "--show-current").strip() or "detached HEAD"
        has_head = subprocess.run(["git", "rev-parse", "--verify", "-q", "HEAD"], capture_output=True).returncode == 0
        status = git("status", "--porcelain=v1", "-z", "--untracked-files=all")
        numstat = git("diff", "--numstat", "HEAD") if has_head else ""
    except RuntimeError as e:
        return {"items": [], "empty": f"git: {e}"}
    stats = {}
    for line in numstat.splitlines():
        parts = line.split("\t")
        if len(parts) == 3:
            stats[parts[2].split(" => ")[-1].rstrip("}")] = (parts[0], parts[1])
    entries = status.split("\0")
    items, i = [], 0
    added = removed = 0
    while i < len(entries) and len(items) < MAX_FILES:
        e = entries[i]
        i += 1
        if len(e) < 4:
            continue
        xy, path = e[:2], e[3:]
        if xy[0] in "RC":
            i += 1  # the old name follows
        code = next((c for c in xy if c != " "), "?")
        a, d = stats.get(path, ("", ""))
        if a.isdigit():
            added += int(a)
        if d.isdigit():
            removed += int(d)
        if xy == "??":
            try:
                with open(path, encoding="utf-8", errors="replace") as f:
                    text = f.read(MAX_DIFF + 1)
                lines = text.splitlines()
                diff = "\n".join("+" + l for l in lines)
                a = str(len(lines))
            except (OSError, UnicodeDecodeError):
                diff = "(binary or unreadable)"
        else:
            try:
                diff = git("diff", "HEAD", "--", path) if has_head else git("diff", "--cached", "--", path)
                diff = "\n".join(l for l in diff.splitlines() if not l.startswith(("diff --git", "index ", "--- ", "+++ ")))
            except RuntimeError as err:
                diff = str(err)
        if len(diff) > MAX_DIFF:
            diff = diff[:MAX_DIFF] + "\n…"
        detail = " ".join(x for x in (f"+{a}" if a and a != "-" else "", f"−{d}" if d and d != "-" else "") if x)
        item = {"title": path, "detail": detail or None, "badge": STATUS.get(code, code), "body": diff,
                "format": "diff", "path": os.path.abspath(path)}
        if has_head:
            item["review"] = {"path": path}  # review comments on its lines (docs/review-comments.md)
        items.append(item)
    note = f"On {branch}: {len(items)} file{'s' if len(items) != 1 else ''} changed"
    if added or removed:
        note += f", +{added} −{removed}"
    # The app draws this button: it opens the review of the changes, where branches can be compared too.
    actions = [{"label": "Review changes", "open": "review"}]
    out = {"items": items, "note": note, "empty": f"On {branch}, nothing has changed since the last commit.",
           "actions": actions}
    if has_head:
        out["review"] = {"base": "HEAD", "head": None}
    return out


def ago(t):
    d = max(0, time.time() - t)
    if d < 60:
        return "just now"
    if d < 3600:
        return f"{int(d // 60)} min ago"
    return f"{int(d // 3600)} h ago" if d < 86400 else time.strftime("%b %d", time.localtime(t))


def panel_tests():
    items = []
    for r in reversed(load_runs()):
        if r.get("passed") is not None:
            counts = f"{r['passed']} passed, {r['failed']} failed"
        else:
            counts = "timed out" if r.get("timed_out") else f"exit {r.get('exit')}"
        body = ""
        if r.get("failures"):
            body = "Failing:\n" + "\n".join(f"  {f}" for f in r["failures"]) + "\n\n"
        body += r.get("tail", "")
        items.append({"title": r["command"], "detail": f"{counts} · {r.get('duration', 0)} s · {ago(r.get('started', 0))}",
                      "status": "ok" if r.get("ok") else "fail", "body": body, "path": r.get("log")})
    return {"items": items, "empty": "No tests run yet in this session.",
            "actions": [{"label": "Run the tests", "prompt": "Run the tests and fix what fails."}]}


PANELS = {"panel-changes": panel_changes, "panel-tests": panel_tests}


def main():
    what = sys.argv[1] if len(sys.argv) > 1 else ""
    if what in PANELS:
        json.dump(PANELS[what](), sys.stdout)
        return 0
    if what != "run-tests":
        print("usage: dev.py run-tests|panel-changes|panel-tests", file=sys.stderr)
        return 2
    raw = sys.stdin.read() if not sys.stdin.isatty() else ""
    try:
        args = json.loads(raw or os.environ.get("LEEWAY_TOOL_ARGS") or "{}")
    except ValueError:
        args = {}
    code, text = tool_run_tests(args if isinstance(args, dict) else {})
    print(text)
    return code


if __name__ == "__main__":
    sys.exit(main())
