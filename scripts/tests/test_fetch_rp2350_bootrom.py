"""Offline checks for the pinned RP2350 boot ROM fetcher."""
import pathlib
import re
import subprocess
import unittest

REPO = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = REPO / "scripts" / "fetch-rp2350-bootrom.sh"


class BootRomFetchArguments(unittest.TestCase):
    def run_script(self, *args):
        return subprocess.run(["bash", str(SCRIPT), *args], capture_output=True, text=True, check=False)

    def test_argument_errors(self):
        for args in [("--out",), ("--revision",), ("--unexpected",), ("--revision", "a5")]:
            with self.subTest(args=args):
                self.assertEqual(self.run_script(*args).returncode, 2)

    def test_help_is_offline(self):
        result = self.run_script("--help")
        self.assertEqual(result.returncode, 0)
        self.assertIn("a2|a3|a4", result.stderr)

    def test_image_hashes_match_the_rust_table(self):
        script = SCRIPT.read_text()
        table = (REPO / "soc" / "rp2350" / "src" / "bootrom.rs").read_text()
        hashes = re.findall(r"bin_sha=([0-9a-f]{64})", script)
        self.assertEqual(len(hashes), 3)
        for digest in hashes:
            self.assertIn(f'"{digest}"', table)


if __name__ == "__main__":
    unittest.main()
