"""Early failures of the opt-in ROM fetcher never need network access."""

import pathlib
import re
import subprocess
import unittest

REPO = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = REPO / "scripts" / "fetch-rp2040-bootrom.sh"


class BootRomFetchArguments(unittest.TestCase):
    def run_script(self, *args):
        return subprocess.run(["bash", str(SCRIPT), *args], capture_output=True, text=True, check=False)

    def test_licence_gate_precedes_download(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 2)
        self.assertIn("GPLv2", result.stderr)
        self.assertIn("--accept-mufplib-licence", result.stderr)

    def test_argument_errors(self):
        for args in [("--out",), ("--stepping",), ("--unexpected",), ("--stepping", "b3")]:
            with self.subTest(args=args):
                self.assertEqual(self.run_script("--accept-mufplib-licence", *args).returncode, 2)

    def test_image_hashes_match_the_rust_table(self):
        script = SCRIPT.read_text()
        table = (REPO / "soc" / "rp2040" / "src" / "bootrom.rs").read_text()
        hashes = re.findall(r"bin_sha=([0-9a-f]{64})", script)
        self.assertEqual(len(hashes), 3)
        for digest in hashes:
            self.assertIn(f'"{digest}"', table)


if __name__ == "__main__":
    unittest.main()
