"""Unit tests for scripts/third_party_licenses.py (stdlib only).

Run: python3 -m unittest discover -s scripts/tests -v
"""

import pathlib
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))

import third_party_licenses as tpl  # noqa: E402


def npm_pkg(root: pathlib.Path, name: str, files: dict[str, str]) -> str:
    d = root / name
    d.mkdir(parents=True)
    for fname, text in files.items():
        (d / fname).write_text(text, encoding="utf-8")
    return str(d)


class FindLicenseFilesTest(unittest.TestCase):
    def test_picks_license_like_files_only(self):
        names = ["package.json", "LICENSE", "README.md", "index.js", "NOTICE"]
        self.assertEqual(tpl.license_file_names(names), ["LICENSE", "NOTICE"])

    def test_accepts_common_spellings(self):
        names = ["LICENSE.md", "licence.txt", "COPYING", "LICENSE-MIT", "LICENSE-APACHE"]
        self.assertEqual(
            tpl.license_file_names(names),
            ["COPYING", "LICENSE-APACHE", "LICENSE-MIT", "LICENSE.md", "licence.txt"],
        )


class RenderNpmTest(unittest.TestCase):
    def test_renders_every_package_with_its_license_text(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            react = npm_pkg(root, "react", {"LICENSE": "MIT License\nCopyright (c) Meta"})
            sched = npm_pkg(root, "scheduler", {"LICENSE": "MIT License\nCopyright (c) Meta 2"})
            listing = {
                "MIT": [
                    {"name": "scheduler", "versions": ["0.27.0"], "paths": [sched],
                     "license": "MIT", "homepage": "https://react.dev/"},
                    {"name": "react", "versions": ["19.2.4"], "paths": [react],
                     "license": "MIT", "homepage": "https://react.dev/"},
                ]
            }
            text = tpl.render_npm(listing)
        # sorted by package name, each with version, license and full text
        self.assertLess(text.index("react 19.2.4"), text.index("scheduler 0.27.0"))
        self.assertIn("Copyright (c) Meta\n", text)
        self.assertIn("Copyright (c) Meta 2", text)
        self.assertIn("License: MIT", text)

    def test_package_without_a_license_file_is_an_error(self):
        # Shipping a bundle without the notice its license requires is the
        # failure this script exists to prevent: refuse instead of skipping.
        with tempfile.TemporaryDirectory() as tmp:
            bare = npm_pkg(pathlib.Path(tmp), "bare", {"package.json": "{}"})
            listing = {"MIT": [{"name": "bare", "versions": ["1.0.0"], "paths": [bare],
                                "license": "MIT"}]}
            with self.assertRaises(tpl.LicenseError):
                tpl.render_npm(listing)

    def test_license_outside_the_allow_list_is_an_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            gpl = npm_pkg(pathlib.Path(tmp), "gpl", {"LICENSE": "GPL"})
            listing = {"GPL-3.0": [{"name": "gpl", "versions": ["1.0.0"], "paths": [gpl],
                                    "license": "GPL-3.0"}]}
            with self.assertRaises(tpl.LicenseError):
                tpl.render_npm(listing)


    def test_disjunction_takes_an_allowed_alternative(self):
        # dompurify is "(MPL-2.0 OR Apache-2.0)": take the permissive alternative and name it.
        with tempfile.TemporaryDirectory() as tmp:
            pkg = npm_pkg(pathlib.Path(tmp), "dompurify", {"LICENSE": "Apache License"})
            listing = {"(MPL-2.0 OR Apache-2.0)": [{"name": "dompurify", "versions": ["3.2.7"],
                                                    "paths": [pkg], "license": "(MPL-2.0 OR Apache-2.0)"}]}
            text = tpl.render_npm(listing)
        self.assertIn("License: Apache-2.0", text)

    def test_conjunction_or_unlisted_alternatives_are_errors(self):
        for expression in ["(MIT AND GPL-3.0)", "(GPL-3.0 OR SSPL-1.0)"]:
            with tempfile.TemporaryDirectory() as tmp:
                pkg = npm_pkg(pathlib.Path(tmp), "x", {"LICENSE": "x"})
                listing = {expression: [{"name": "x", "versions": ["1.0.0"], "paths": [pkg],
                                         "license": expression}]}
                with self.assertRaises(tpl.LicenseError, msg=expression):
                    tpl.render_npm(listing)

class AllowListTest(unittest.TestCase):
    def test_the_packaged_configuration_is_a_copy_of_the_root_one(self):
        # A symlink becomes a text file in a Windows checkout, and notalawyer
        # then silently uses its own defaults.
        repo = pathlib.Path(__file__).resolve().parents[2]
        packaged = repo / "cli/about.toml"
        self.assertFalse(packaged.is_symlink())
        self.assertEqual(packaged.read_text(), (repo / "about.toml").read_text())

    def test_matches_deny_toml_and_about_toml(self):
        # The npm check, cargo-deny and cargo-about must accept the same set.
        repo = pathlib.Path(__file__).resolve().parents[2]
        self.assertEqual(tpl.read_allow_list(repo / "deny.toml", "allow"),
                         tpl.ALLOWED_LICENSES)
        self.assertEqual(tpl.read_allow_list(repo / "about.toml", "accepted"),
                         tpl.ALLOWED_LICENSES)


class FirmwareTest(unittest.TestCase):
    def test_notices(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as tmp:
            sdk = pathlib.Path(tmp)
            files = tpl.firmware_files(sdk)
            for name in ("cmsis_6", "hal_rpi_pico", "stm32f4xx", "stm32h7xx",
                         "COPYING.picolibc", "COPYING.RUNTIME", "zephyr/LICENSE"):
                self.assertTrue(any(name in str(path) for path in files), name)
            with self.assertRaisesRegex(tpl.LicenseError, "missing"):
                tpl.firmware_notices(sdk)
            with patch.object(tpl, "firmware_files", return_value=[tpl.REPO / "LICENSE"]), \
                    patch.object(tpl, "cargo_about", return_value="crates") as about:
                cache = sdk / "reports"
                text = tpl.firmware_notices(sdk, cache)
                self.assertEqual(tpl.firmware_notices(sdk, cache), text)
                manifests = [call.args[0] for call in about.call_args_list]
                self.assertEqual(len(manifests), 9)
                self.assertEqual({p.parents[2].name for p in manifests}, {
                    "blue-pill", "nucleo-f411re", "nucleo-f446re", "nucleo-g071rb",
                    "nucleo-h743zi2", "nucleo-l476rg", "rp2040", "ch32x035", "nrf52840-dk",
                })
                self.assertIn("Embassy project contributors", text)
                self.assertIn("2026 Takumi Sueda", text)
                self.assertIn("2024-2025 haoict", text)
                self.assertIn("GCC Runtime Library Exception", text)
                self.assertIn("Mozilla Public License", text)

    def test_game_notice_names_the_built_commit(self):
        commit = subprocess.run(["git", "rev-parse", ":third_party/dma-cpu"], cwd=tpl.REPO,
                                capture_output=True, text=True, check=True).stdout.strip()
        notices = (tpl.REPO / "THIRD_PARTY_NOTICES.md").read_text(encoding="utf-8")
        self.assertIn(f"dma-cpu/tree/{commit}", notices)


class CliNoticeTest(unittest.TestCase):
    def test_cli_stages_npm_and_pin_data(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            react = npm_pkg(root, "react", {"LICENSE": "React license"})
            listing = {"MIT": [{"name": "react", "versions": ["19"], "paths": [react]}]}
            out = root / "notice"
            with patch.object(tpl, "npm_licenses", return_value=listing), \
                    patch.object(tpl, "cargo_about", side_effect=AssertionError):
                self.assertEqual(tpl.main(["cli", str(out)]), 0)
            self.assertIn("React license", out.read_text())
            self.assertIn("2020, STMicroelectronics", out.read_text())


if __name__ == "__main__":
    unittest.main()
