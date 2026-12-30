"""Check the artifact paths cargo-binstall resolves against the release workflow."""

import pathlib
import re
import tomllib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]


class BinstallTest(unittest.TestCase):
    def test_release_archives(self):
        workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]
        manifest = tomllib.loads((ROOT / "cli/Cargo.toml").read_text())
        package = manifest["package"]
        self.assertEqual(package["name"], "mimop-cli")
        self.assertEqual(manifest["bin"][0]["name"], "mimop")
        meta = package["metadata"]["binstall"]
        self.assertIn("quick-install", meta["disabled-strategies"])
        workflow = (ROOT / ".github/workflows/release.yml").read_text()
        build = workflow.split("\n  build:", 1)[1].split("\n  github-release:", 1)[0]
        targets = re.findall(r"- target: (\S+)\s+os: (\S+)", build)
        self.assertCountEqual(targets, [
            ("x86_64-unknown-linux-gnu", "ubuntu-22.04"),
            ("aarch64-unknown-linux-gnu", "ubuntu-22.04-arm"),
            ("aarch64-apple-darwin", "macos-15"),
            ("x86_64-pc-windows-msvc", "windows-2025"),
        ])
        archive = build.split("- name: Archive", 1)[1]
        self.assertIn('VERSION: ${{ needs.verify.outputs.version }}', archive)
        self.assertIn('--license-notice > "dist/$name/THIRD-PARTY-LICENSES.txt"', archive)
        version = workspace["version"]
        for target, _ in targets:
            with self.subTest(target=target):
                windows = "windows" in target
                fmt = meta["overrides"].get(target, {}).get("pkg-fmt", meta["pkg-fmt"])
                self.assertEqual(fmt, "zip" if windows else "tgz")
                values = {"repo": workspace["repository"], "version": version,
                          "name": package["name"], "bin": manifest["bin"][0]["name"], "target": target,
                          "archive-suffix": ".zip" if windows else ".tar.gz",
                          "binary-ext": ".exe" if windows else ""}

                def expand(template):
                    return re.sub(r"{ ([\w-]+) }", lambda m: values[m[1]], template)

                script = archive.replace("${{ matrix.target }}", target).replace("${VERSION}", version)
                name = re.search(r'name="([^"]+)"', script)[1]
                script = script.replace("$name", name)
                branches = script.split(f'if [[ "{target}" == *windows* ]]; then')[1].split("else")
                branch = branches[0 if windows else 1]
                pattern = r'7z a -tzip "([^"]+)" "([^"]+)"' if windows else r'tar -C dist -czf "dist/([^"]+)" "([^"]+)"'
                filename, directory = re.search(pattern, branch).groups()
                binary, destination = re.search(rf'cp "target/{target}/release/([^"]+)" "dist/([^"]+)/"', branch).groups()
                self.assertEqual(directory, destination)
                self.assertEqual(expand(meta["bin-dir"]), f"{directory}/{binary}")
                self.assertEqual(expand(meta["pkg-url"]),
                                 f'{workspace["repository"]}/releases/download/v{version}/{filename}')
