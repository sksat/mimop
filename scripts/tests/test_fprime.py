"""Offline checks for the paired F Prime checkouts."""
import os
import pathlib
import re
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "fprime.sh"
PINS = r"^(?:fprime|zephyr)_sha=([0-9a-f]{40})$"


class FPrimeFetch(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = pathlib.Path(temp.name)
        self.out = self.root / "sources"
        self.script = SCRIPT
        self.env = dict(os.environ, GIT_ALLOW_PROTOCOL="file", GIT_CONFIG_GLOBAL="/dev/null",
                        GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_COUNT="1",
                        GIT_CONFIG_KEY_0=f"url.{self.root.as_uri()}/.insteadOf",
                        GIT_CONFIG_VALUE_0="https://github.com/")

    def run_script(self, *args):
        return subprocess.run(["bash", self.script, *args], env=self.env, cwd=self.root,
                              capture_output=True, text=True, check=False)

    def test_argument_errors(self):
        for args in [("--out",), ("--out", ""), ("--unexpected",)]:
            with self.subTest(args=args):
                self.assertEqual(self.run_script(*args).returncode, 2)

    def test_help_is_offline(self):
        for flag in ["--help", "-h"]:
            result = self.run_script(flag)
            self.assertEqual(result.returncode, 0)
            self.assertIn("--out DIR", result.stderr)

    def test_full_pins(self):
        self.assertEqual(len(re.findall(PINS, SCRIPT.read_text(), re.M)), 2)

    def test_refuses_existing_directory(self):
        self.out.mkdir()
        marker = self.out / ".keep"
        marker.write_text("mine")
        result = self.run_script("--out", self.out)
        self.assertEqual(result.returncode, 1)
        self.assertIn("fprime", result.stderr)
        self.assertEqual(list(self.out.iterdir()), [marker])
        self.assertEqual(marker.read_text(), "mine")

    def local_repo(self, name):
        repo = self.root / name

        def git(*args):
            return subprocess.check_output(["git", "-C", repo, *args], env=self.env, text=True).strip()

        repo.mkdir(parents=True)
        git("init", "-q")
        (repo / ".gitignore").write_text("ignored\n")
        git("add", ".gitignore")
        git("-c", "user.name=test", "-c", "user.email=test@example.org", "commit", "-qm", "fixture")
        return git("rev-parse", "HEAD")

    def test_missing_commit_cleans_staging(self):
        self.local_repo("nasa/fprime.git")
        result = self.run_script("--out", self.out)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(re.findall(PINS, SCRIPT.read_text(), re.M)[0], result.stderr)
        self.assertEqual(list(self.root.iterdir()), [self.root / "nasa"])

    def pin_local_repos(self):
        pins = iter([self.local_repo("nasa/fprime.git"), self.local_repo("fprime-community/fprime-zephyr.git")])
        self.script = self.root / "fetch.sh"
        self.script.write_text(re.sub(PINS, lambda m: m[0].replace(m[1], next(pins)), SCRIPT.read_text(), flags=re.M))

    def test_leftover_staging_directories(self):
        self.pin_local_repos()
        self.out = self.root / "sources [1]*"
        result = self.run_script("--out", self.out)
        self.assertEqual(result.returncode, 0, result.stderr)
        leftovers = [self.root / f"{self.out.name}.tmp.{suffix}" for suffix in ("one", "two words")]
        for path in leftovers:
            path.mkdir()
        (self.root / "sources 1.tmp.unrelated").mkdir()
        (self.root / f"{self.out.name}.tmp.file").touch()
        result = self.run_script("--out", self.out)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, f"export ESSIUN_FPRIME={self.out}\n")
        self.assertEqual(len(result.stderr.splitlines()), 1)
        self.assertIn("interrupted or concurrent", result.stderr)
        self.assertIn("can be deleted when no other run is active", result.stderr)
        self.assertNotIn("unrelated", result.stderr)
        self.assertNotIn(".tmp.file", result.stderr)
        for path in leftovers:
            self.assertIn(str(path), result.stderr)
            self.assertTrue(path.is_dir())

    def test_install_reuse_and_dirty_trees(self):
        self.pin_local_repos()
        self.out.mkdir()
        for _ in range(2):
            result = self.run_script("--out", self.out)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, f"export ESSIUN_FPRIME={self.out}\n")
        self.script = SCRIPT
        result = self.run_script("--out", self.out)
        self.assertEqual(result.returncode, 1)
        self.assertIn("HEAD", result.stderr)
        self.script = self.root / "fetch.sh"
        for name in ["ignored", "untracked", ".gitignore"]:
            path = self.out / "fprime-zephyr" / name
            path.write_text("mine")
            result = self.run_script("--out", self.out)
            self.assertEqual(result.returncode, 1)
            self.assertIn(name, result.stderr)
            self.assertEqual(path.read_text(), "mine")
            path.unlink()


if __name__ == "__main__":
    unittest.main()
