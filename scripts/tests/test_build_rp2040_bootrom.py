"""Early failures of the opt-in ROM builder never need network access."""

import os
import pathlib
import subprocess
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "build-rp2040-bootrom.sh"


class BootRomBuildArguments(unittest.TestCase):
    def run_script(self, *args):
        env = os.environ.copy()
        env.pop("ARM_GCC9_ROOT", None)
        return subprocess.run(["bash", str(SCRIPT), *args], env=env, capture_output=True, text=True, check=False)

    def test_licence_gate_precedes_build(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 2)
        self.assertIn("GPLv2", result.stderr)
        self.assertIn("--accept-mufplib-licence", result.stderr)

    def test_argument_errors(self):
        for args in [("--out",), ("--unexpected",)]:
            with self.subTest(args=args):
                self.assertEqual(self.run_script(*args).returncode, 2)

    def test_acceptance_requires_toolchain(self):
        result = self.run_script("--accept-mufplib-licence")
        self.assertEqual(result.returncode, 2)
        self.assertIn("ARM_GCC9_ROOT", result.stderr)


if __name__ == "__main__":
    unittest.main()
