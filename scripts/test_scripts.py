#!/usr/bin/env python3
"""Tests of the development scripts and of the commit guard: `python3 scripts/test_scripts.py`."""

import importlib.util
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def load(path):
    spec = importlib.util.spec_from_file_location(Path(path).stem.replace("-", "_"), ROOT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


guard = load(".claude/hooks/guard-commit.py")
checks = load("scripts/check-changed.py")
gateway = load("scripts/caddy_order.py")


class Guard(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.main, cls.tree = f"{cls.tmp.name}/main", f"{cls.tmp.name}/tree"
        git = ["git", "-c", "user.name=t", "-c", "user.email=t@t.test", "-c", "core.hooksPath=/dev/null"]
        subprocess.run([*git, "init", "-q", "-b", "main", cls.main], check=True)
        subprocess.run([*git, "-C", cls.main, "commit", "-q", "--allow-empty", "-m", "x"], check=True)
        subprocess.run([*git, "init", "-q", f"{cls.tmp.name}/other"], check=True)
        Path(cls.main, "docs").mkdir()
        guard.PROJECT = cls.main
        subprocess.run([*git, "-C", cls.main, "worktree", "add", "-q", cls.tree], check=True, capture_output=True)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_refuses_everything_at_once(self):
        for command in [
            "git add -A", "git add .", "git add --all && git commit -m x", "git add -u", "git add -Av",
            "git commit -am 'x'", "git commit -a", "git commit --all -m x", "git commit -qam x",
            "cargo fmt\ngit add -A\ngit commit -m x", "FOO=1 git add .", "git -c a.b=c add -A",
            f"cd {self.main} && git add -A", f"git -C {self.main} add .", "(git add -A)", "true;git add -A", "cd docs && git add -A",
        ]:
            self.assertIsNotNone(guard.verdict(command, self.main), command)

    def test_lets_the_rest_through(self):
        for command in [
            "git add a.rs b.rs", "git add -p a.rs", "git add ./a.rs .claude", "git add -A mosaic/docs", "git commit -m 'add -A'", "git commit -m '-a'",
            "git commit --amend --no-edit", "git commit -F - <<'E'\nfeat: x\n\ngit add -A\nE", "git commit -ma",
            "git commit -m \"$(cat <<'E'\nit's git commit -a\nE\n)\"", "echo git add -A", "git status", "git diff --all", "",
            "git log --author=a -- .", "git add -n .", "cd docs && git add .", f"cd {self.tmp.name}/other && git add -A",
        ]:
            self.assertIsNone(guard.verdict(command, self.main), command)

    def test_a_worktree_belongs_to_one_session(self):
        self.assertIsNone(guard.verdict("git add -A", self.tree))
        self.assertIsNone(guard.verdict(f"cd {self.tree} && git add -A", self.main))
        self.assertIsNotNone(guard.verdict(f"git -C {self.main} add -A", self.tree))


class Changed(unittest.TestCase):
    def crates(self, *files):
        return checks.crates_to_test(list(files))

    def names(self, steps):
        return [s[0] for s in steps]

    def test_a_crate_and_what_depends_on_it(self):
        self.assertEqual(self.crates("todos/server/src/lib.rs"), ({"todos"}, {"todos", "baldosa"}))
        self.assertEqual(self.crates("bus/server/src/lib.rs")[0], {"bus-app"})
        self.assertLessEqual({"bus", "tiles", "store", "messaging", "baldosa"}, self.crates("bus/src/lib.rs")[1])

    def test_files_read_from_other_folders(self):
        self.assertEqual(self.crates("messaging/server/copy/store.receipt.md")[0], {"messaging", "cms"})
        self.assertEqual(self.crates("mosaic/apps/timer/app.json")[0], {"mosaic"})
        self.assertIn("bui-server", self.crates("bui/contracts/editor-markdown.json")[0])

    def test_docs_need_nothing(self):
        files = ["docs/board.md", "cms/docs/cms.md", "README.md", "identity/docs/identity.md"]
        self.assertEqual(checks.rust_steps(files) + checks.web_steps(files) + checks.other_steps(files), [])
        self.assertEqual(checks.device_steps(files), ([], []))

    def test_says_what_no_check_covers(self):
        files = ["landing/index.html", "docs/x.svg", "todos/server/src/lib.rs", ".claude/hooks/guard-commit.py", "justfile"]
        self.assertEqual(checks.uncovered(files), ["landing/index.html"])

    def test_the_lock_file_means_everything(self):
        self.assertIn("tiles-core", self.crates("Cargo.lock")[1])
        self.assertEqual(len(checks.web_steps(["pnpm-lock.yaml"])), len(checks.WEB) + 1)

    def test_web_and_device(self):
        self.assertEqual(len(checks.web_steps(["cms/web/src/main.tsx"])), 1)
        self.assertEqual(self.names(checks.device_steps(["mosaic/device/apps/pomodoro/main/x.c"])[0]), ["device test: pomodoro"])
        self.assertLessEqual({"device test: os", "device test: bui", "device test: tiles"},
                             set(self.names(checks.device_steps(["mosaic/device/components/ui/ui.c"])[0])))


class GatewayOrder(unittest.TestCase):
    def test_a_rule_behind_a_wider_one_is_found(self):
        def rule(*paths, group="g"):
            return {"group": group, "match": [{"path": list(paths)}]}

        api, site = rule("/mosaic/api/*"), rule("/mosaic/*")
        self.assertEqual(gateway.hidden([api, site]), [])
        self.assertEqual(gateway.hidden([site, api]), [("/mosaic/api/*", "/mosaic/*")])
        nested = [{"handle": [{"handler": "subroute", "routes": [site, api]}]}]
        self.assertEqual(len(gateway.hidden(nested)), 1)
        # Rules that all run (no group) hide nothing.
        self.assertEqual(gateway.hidden([rule("/*", group=None), rule("/a", group=None)]), [])


if __name__ == "__main__":
    unittest.main()
