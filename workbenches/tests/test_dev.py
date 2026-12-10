"""Tests for the dev workbench's tool and panels. Run with `python3 -m unittest discover workbenches/tests`."""

import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "..", "dev", "tools", "dev.py")
sys.path.insert(0, os.path.dirname(TOOL))
import dev  # noqa: E402


def put(name, text):
    with open(name, "w") as f:
        f.write(text)


class DevTools(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.work = os.path.join(self.tmp.name, "work")
        self.session = os.path.join(self.tmp.name, "session")
        os.makedirs(self.work)
        os.makedirs(self.session)

    def tearDown(self):
        self.tmp.cleanup()

    def run_tool(self, what, args=None):
        env = dict(os.environ, LEEWAY_SESSION=self.session, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
                   GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com")
        r = subprocess.run([sys.executable, TOOL, what], input=json.dumps(args or {}), capture_output=True, text=True,
                           cwd=self.work, env=env, timeout=60)
        return r.returncode, r.stdout

    def sh(self, *cmd):
        subprocess.run(cmd, cwd=self.work, check=True, capture_output=True,
                       env=dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
                                GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com"))

    def test_changes_panel(self):
        code, out = self.run_tool("panel-changes")
        self.assertIn("isn't in a git repository", json.loads(out)["empty"])
        self.sh("git", "init", "-q", "-b", "main")
        with open(os.path.join(self.work, "a.txt"), "w") as f:
            f.write("one\ntwo\n")
        self.sh("git", "add", "a.txt")
        self.sh("git", "commit", "-qm", "first")
        self.assertEqual(json.loads(self.run_tool("panel-changes")[1])["items"], [])
        with open(os.path.join(self.work, "a.txt"), "w") as f:
            f.write("one\nthree\n")
        with open(os.path.join(self.work, "new file.txt"), "w") as f:
            f.write("hello\n")
        p = json.loads(self.run_tool("panel-changes")[1])
        by = {i["title"]: i for i in p["items"]}
        self.assertEqual(by["a.txt"]["badge"], "changed")
        self.assertEqual(by["a.txt"]["detail"], "+1 −1")
        self.assertIn("-two\n+three", by["a.txt"]["body"])
        self.assertEqual(by["new file.txt"]["badge"], "new")
        self.assertEqual(by["new file.txt"]["body"], "+hello")
        self.assertIn("On main: 2 files changed", p["note"])
        self.assertEqual(p["actions"], [{"label": "Review changes", "open": "review"}])
        # Review comments: the list names its diff, each file its path in the repository.
        self.assertEqual(p["review"], {"base": "HEAD", "head": None})
        self.assertEqual(by["new file.txt"]["review"], {"path": "new file.txt"})

    def test_run_tests_records_runs(self):
        code, out = self.run_tool("run-tests")
        self.assertEqual(code, 1)
        self.assertIn("couldn't tell how", out)
        script = "echo 'FAILED tests/test_x.py::test_b - assert 1 == 2'; echo '3 passed, 1 failed in 0.1s'; exit 1"
        code, out = self.run_tool("run-tests", {"command": script})
        self.assertEqual(code, 1)
        self.assertIn("3 passed, 1 failed", out.splitlines()[1])
        self.assertIn("failing: tests/test_x.py::test_b", out)
        code, out = self.run_tool("run-tests", {"command": "echo 'test result: ok. 4 passed; 0 failed; 0 ignored'"})
        self.assertEqual(code, 0, out)
        items = json.loads(self.run_tool("panel-tests")[1])["items"]
        self.assertEqual([i["status"] for i in items], ["ok", "fail"])
        self.assertTrue(items[0]["detail"].startswith("4 passed, 0 failed"))
        self.assertIn("tests/test_x.py::test_b", items[1]["body"])
        self.assertTrue(os.path.isfile(items[1]["path"]))

    def test_counting(self):
        cargo = ("test a ... ok\ntest b::c ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored\n"
                 "test result: ok. 3 passed; 0 failed; 0 ignored\n")
        self.assertEqual(dev.count(cargo), (4, 1, ["b::c"]))
        jest = "  ✕ adds numbers (5 ms)\nTests:       1 failed, 6 passed, 7 total\n"
        self.assertEqual(dev.count(jest), (6, 1, ["adds numbers"]))
        go = "--- FAIL: TestX (0.00s)\n--- PASS: TestY (0.00s)\nFAIL\nFAIL\tpkg\t0.1s\n"
        self.assertEqual(dev.count(go), (1, 1, ["TestX"]))
        self.assertEqual(dev.count("nothing to see"), (None, None, []))

    def test_detect(self):
        cwd = os.getcwd()
        os.chdir(self.work)
        try:
            self.assertIsNone(dev.detect())
            put("Makefile", "test:\n\ttrue\n")
            self.assertEqual(dev.detect(), "make test")
            put("go.mod", "module x\n")
            self.assertEqual(dev.detect(), "go test ./...")
            put("package.json", '{"scripts": {"test": "jest"}}')
            self.assertEqual(dev.detect(), "npm test --silent")
            put("Cargo.toml", "[package]\n")
            self.assertEqual(dev.detect(), "cargo test")
        finally:
            os.chdir(cwd)


if __name__ == "__main__":
    unittest.main()
