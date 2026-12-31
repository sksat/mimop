"""Unit tests for scripts/release.py (stdlib only).

Run: python3 -m unittest discover -s scripts/tests -v
"""

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))

import release  # noqa: E402


def pkg(name, deps=(), dev_deps=(), publish=None, **meta):
    """Build a minimal `cargo metadata` package entry."""
    dependencies = [
        {"name": d, "kind": None, "path": f"/ws/{d}", "req": "^0.1.0"} for d in deps
    ] + [
        # path-only dev-dependency (no `version`): cargo reports req "*"
        {"name": d, "kind": "dev", "path": f"/ws/{d}", "req": "*"}
        for d in dev_deps
    ]
    base = {
        "name": name,
        "version": "0.1.0",
        "publish": publish,
        "dependencies": dependencies,
        "manifest_path": f"/ws/{name}/Cargo.toml",
        "description": f"{name} crate",
        "license": "MPL-2.0",
        "repository": "https://github.com/sksat/mimop",
        "homepage": "https://github.com/sksat/mimop",
        "documentation": f"https://docs.rs/{name}",
        "readme": "../README.md",
        "keywords": ["emulator"],
        "categories": ["emulators"],
    }
    base.update(meta)
    return base


WORKSPACE = [
    pkg("mimop-cli", deps=["mimop", "mimop-pico", "mimop-arduino-uno"]),
    pkg("mimop-pico", deps=["mimop-rp2040", "mimop"],
        dev_deps=["mimop-testkit"]),
    pkg("mimop-rp2040", deps=["mimop", "mimop-rp-common"],
        dev_deps=["mimop-testkit"]),
    pkg("mimop-rp-common", deps=["mimop"]),
    pkg("mimop-arduino-uno", deps=["mimop", "mimop-atmega328p"]),
    pkg("mimop-atmega328p", deps=["mimop"]),
    pkg("mimop-scenario-ts", deps=["mimop"]),
    pkg("mimop"),
    pkg("mimop-testkit", deps=["mimop"], publish=[]),
    pkg("mimop-wasm", deps=["mimop", "mimop-pico"], publish=[]),
]


class PublishOrderTest(unittest.TestCase):
    def test_excludes_publish_false_crates(self):
        order = release.publish_order(WORKSPACE)
        self.assertNotIn("mimop-testkit", order)
        self.assertNotIn("mimop-wasm", order)

    def test_every_dependency_precedes_its_dependent(self):
        order = release.publish_order(WORKSPACE)
        pos = {name: i for i, name in enumerate(order)}
        for p in WORKSPACE:
            if p["name"] not in pos:
                continue
            for d in p["dependencies"]:
                if d["kind"] == "dev" or d["name"] not in pos:
                    continue
                self.assertLess(pos[d["name"]], pos[p["name"]],
                                f"{d['name']} must be published before {p['name']}")

    def test_layered_and_deterministic(self):
        # Leaves first (alphabetical within a layer), then SoC-common, SoCs,
        # boards, and the CLI last; input order must not matter.
        expected = [
            "mimop", "mimop-atmega328p", "mimop-rp-common", "mimop-scenario-ts",
            "mimop-arduino-uno", "mimop-rp2040",
            "mimop-pico",
            "mimop-cli",
        ]
        self.assertEqual(release.publish_order(WORKSPACE), expected)
        self.assertEqual(release.publish_order(list(reversed(WORKSPACE))), expected)

    def test_dev_dependency_cycles_are_ignored(self):
        ws = [pkg("a", dev_deps=["b"]), pkg("b", deps=["a"])]
        self.assertEqual(release.publish_order(ws), ["a", "b"])

    def test_versioned_dev_dependency_is_published_first(self):
        # crates.io requires every dependency listed in the uploaded manifest
        # to exist, dev-dependencies included. cargo keeps a dev-dependency
        # that carries a `version`, so its target must be published first,
        # even when it would otherwise sort later.
        ws = [pkg("a", dev_deps=["b"]), pkg("b")]
        self.assertEqual(release.publish_order(ws), ["a", "b"])  # path-only: free
        ws[0]["dependencies"][0]["req"] = "^0.1.0"
        self.assertEqual(release.publish_order(ws), ["b", "a"])

    def test_versioned_dev_dependency_cycle_is_an_error(self):
        ws = [pkg("a", dev_deps=["b"]), pkg("b", deps=["a"])]
        ws[0]["dependencies"][0]["req"] = "^0.1.0"
        with self.assertRaises(release.ReleaseError):
            release.publish_order(ws)

    def test_normal_dependency_cycle_is_an_error(self):
        ws = [pkg("a", deps=["b"]), pkg("b", deps=["a"])]
        with self.assertRaises(release.ReleaseError):
            release.publish_order(ws)

    def test_publishable_crate_depending_on_unpublishable_one_is_an_error(self):
        ws = [pkg("a", deps=["hidden"]), pkg("hidden", publish=[])]
        with self.assertRaises(release.ReleaseError):
            release.publish_order(ws)

    def test_versioned_dev_dependency_on_unpublishable_crate_is_an_error(self):
        # cargo keeps a dev-dependency that carries a `version` in the packaged
        # manifest, so it must resolve on crates.io: a publish=false target
        # would make `cargo publish` fail.
        ws = [pkg("a", dev_deps=["kit"]), pkg("kit", publish=[])]
        self.assertEqual(release.publish_order(ws), ["a"])  # path-only: stripped
        ws[0]["dependencies"][0]["req"] = "^0.1.0"
        with self.assertRaises(release.ReleaseError):
            release.publish_order(ws)


class TagTest(unittest.TestCase):
    def test_matching_tag(self):
        release.check_tag("v0.1.0", "0.1.0")
        release.check_tag("refs/tags/v1.2.3-rc.1", "1.2.3-rc.1")

    def test_mismatched_or_malformed_tag(self):
        for tag in ["v0.1.1", "0.1.0", "v0.1", "release-0.1.0", "v0.1.0 "]:
            with self.subTest(tag=tag), self.assertRaises(release.ReleaseError):
                release.check_tag(tag, "0.1.0")

    def test_workspace_version_requires_single_version(self):
        self.assertEqual(release.workspace_version(WORKSPACE), "0.1.0")
        skewed = WORKSPACE + [pkg("mimop-extra", version="0.2.0")]
        with self.assertRaises(release.ReleaseError):
            release.workspace_version(skewed)

    def test_workspace_version_ignores_unpublished_crates(self):
        ws = WORKSPACE + [pkg("mimop-private", version="9.9.9", publish=[])]
        self.assertEqual(release.workspace_version(ws), "0.1.0")


class MetadataLintTest(unittest.TestCase):
    def test_complete_metadata_passes(self):
        self.assertEqual(release.lint_metadata(pkg("mimop")), [])

    def test_missing_fields_are_reported(self):
        for field in ["description", "license", "repository", "readme", "documentation"]:
            with self.subTest(field=field):
                problems = release.lint_metadata(pkg("x", **{field: None}))
                self.assertTrue(any(field in p for p in problems), problems)

    def test_keyword_rules(self):
        too_many = pkg("x", keywords=["a", "b", "c", "d", "e", "f"])
        self.assertTrue(release.lint_metadata(too_many))
        bad_chars = pkg("x", keywords=["cortex m"])
        self.assertTrue(release.lint_metadata(bad_chars))
        too_long = pkg("x", keywords=["a" * 21])
        self.assertTrue(release.lint_metadata(too_long))

    def test_category_must_be_a_known_crates_io_slug(self):
        self.assertTrue(release.lint_metadata(pkg("x", categories=["emulator"])))
        self.assertEqual(
            release.lint_metadata(pkg("x", categories=["development-tools::testing"])), [])


class PackageContentsTest(unittest.TestCase):
    def test_allowed_files(self):
        files = [
            "Cargo.toml", "Cargo.toml.orig", "Cargo.lock", ".cargo_vcs_info.json",
            "README.md", "LICENSE", "src/lib.rs", "src/cpu/mod.rs", "src/ts/prelude.js",
        ]
        self.assertEqual(release.check_package_files("mimop-x", files), [])

    def test_cli_requires_its_license_configuration(self):
        files = ["README.md", "LICENSE", "build.rs"]
        self.assertEqual(release.check_package_files("mimop-cli", files),
                         ["mimop-cli: package is missing about.toml"])
        self.assertTrue(release.check_package_files("mimop", ["README.md", "LICENSE", "about.toml"]))

    def test_native_web_assets_only_ship_with_cli(self):
        files = ["README.md", "LICENSE", "about.toml", "build.rs", "web-ui/index.html", "web-ui/firmware/manifest.json", "web-ui/assets/main.js"]
        self.assertEqual(release.check_package_files("mimop-cli", files), [])
        self.assertTrue(release.check_package_files("mimop-x", files))
        self.assertTrue(release.check_package_files("mimop-cli", files + ["web-ui/bad.wasm"]))
        self.assertTrue(release.check_package_files("mimop-cli", files + ["web-ui/firmware/blink.elf"]))

    def test_tests_and_vendored_files_are_rejected(self):
        for bad in [
            "tests/e2e.rs",
            "tests/firmware/pico_sdk_dcp/dcp_canned.inc.S",
            "benches/step.rs",
            "THUMB32_COVERAGE.md",
            "proptest-regressions/cpu.txt",
            "tests/fixtures/scenario.js",
        ]:
            with self.subTest(file=bad):
                problems = release.check_package_files(
                    "mimop-x", ["Cargo.toml", "LICENSE", "README.md", "src/lib.rs", bad])
                self.assertEqual(len(problems), 1, problems)

    def test_package_must_ship_license_and_readme(self):
        problems = release.check_package_files("mimop-x", ["Cargo.toml", "src/lib.rs"])
        self.assertTrue(any("LICENSE" in p for p in problems))
        self.assertTrue(any("README.md" in p for p in problems))


class IndexPathTest(unittest.TestCase):
    def test_sparse_index_paths(self):
        self.assertEqual(release.sparse_index_path("mimop"), "mi/mo/mimop")
        self.assertEqual(release.sparse_index_path("Abc"), "3/a/abc")
        self.assertEqual(release.sparse_index_path("ab"), "2/ab")
        self.assertEqual(release.sparse_index_path("a"), "1/a")

    def test_published_versions_parsing(self):
        body = '{"name":"x","vers":"0.1.0"}\n{"name":"x","vers":"0.2.0","yanked":true}\n'
        self.assertEqual(release.parse_index_versions(body), {"0.1.0", "0.2.0"})


class FakeRegistry:
    """Records publish attempts; fails the first `failures[name]` of them."""

    def __init__(self, published=(), failures=None):
        self.published = set(published)
        self.failures = dict(failures or {})
        self.attempts = []
        self.sleeps = []

    def is_published(self, name):
        return name in self.published

    def run(self, name):
        self.attempts.append(name)
        if self.failures.get(name, 0) > 0:
            self.failures[name] -= 1
            return False
        self.published.add(name)
        return True

    def sleep(self, seconds):
        self.sleeps.append(seconds)


class PublishableCheckoutTest(unittest.TestCase):
    def test_accepts_only_the_tagged_commit_with_the_browser_client(self):
        web = release.WEB_UI_FILES
        release.check_publishable_checkout("0.2.0", {"v0.2.0", "other"}, web, "")
        for tags, files in [(set(), web), ({"v0.1.0"}, web), ({"v0.2.0"}, set())]:
            with self.assertRaises(release.ReleaseError):
                release.check_publishable_checkout("0.2.0", tags, files, "")


class PublishCommandTest(unittest.TestCase):
    def test_only_the_crate_with_the_browser_client_may_hold_ignored_files(self):
        # Cargo reports the git-ignored cli/web-ui as uncommitted changes.
        self.assertNotIn("--allow-dirty", release.publish_command("mimop", no_verify=True))
        self.assertIn("--allow-dirty", release.publish_command("mimop-cli", no_verify=False))

    def test_refuses_uncommitted_changes_in_that_crate(self):
        with self.assertRaises(release.ReleaseError):
            release.check_publishable_checkout("0.2.0", {"v0.2.0"}, release.WEB_UI_FILES, " M cli/src/run.rs")


class CratesBeforeTest(unittest.TestCase):
    def test_leaves_out_the_named_crate_and_what_follows(self):
        order = ["mimop", "board", "mimop-cli"]
        self.assertEqual(release.crates_before(order, None), order)
        self.assertEqual(release.crates_before(order, "mimop-cli"), ["mimop", "board"])
        with self.assertRaises(release.ReleaseError):
            release.crates_before(order, "typo")


class PublishAllTest(unittest.TestCase):
    def publish(self, reg, order, **kw):
        kw.setdefault("retries", 0)
        kw.setdefault("retry_wait", 600)
        kw.setdefault("delay", 0)
        return release.publish_all(order, reg.is_published, reg.run, reg.sleep, **kw)

    def test_publishes_in_order_and_skips_existing_versions(self):
        reg = FakeRegistry(published={"b"})
        self.publish(reg, ["a", "b", "c"])
        self.assertEqual(reg.attempts, ["a", "c"])

    def test_retries_after_waiting(self):
        # crates.io rate-limits brand-new crate names; a rejected publish is
        # retried after `retry_wait` seconds.
        reg = FakeRegistry(failures={"b": 2})
        self.publish(reg, ["a", "b", "c"], retries=3, retry_wait=615)
        self.assertEqual(reg.attempts, ["a", "b", "b", "b", "c"])
        self.assertEqual(reg.sleeps.count(615), 2)

    def test_a_failure_that_actually_published_is_not_retried(self):
        reg = FakeRegistry(failures={"a": 1})
        orig_run = reg.run

        def run_then_appear(name):
            ok = orig_run(name)
            reg.published.add(name)  # e.g. cargo timed out waiting for the index
            return ok

        release.publish_all(["a", "b"], reg.is_published, run_then_appear, reg.sleep,
                            retries=3, retry_wait=1, delay=0)
        self.assertEqual(reg.attempts, ["a", "b"])

    def test_gives_up_after_retries(self):
        reg = FakeRegistry(failures={"a": 5})
        with self.assertRaises(release.ReleaseError):
            self.publish(reg, ["a", "b"], retries=2)
        self.assertEqual(reg.attempts, ["a", "a", "a"])


CHANGELOG = """# Changelog

Intro text.

## [Unreleased]

### Added
- something new

## [0.2.0] - 2027-01-01

### Fixed
- a bug

## [0.1.0] - 2026-11-30

### Added
- first release

[Unreleased]: https://github.com/sksat/mimop/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/sksat/mimop/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/sksat/mimop/releases/tag/v0.1.0
"""


class ChangelogTest(unittest.TestCase):
    def test_extracts_the_section_body(self):
        self.assertEqual(release.changelog_section(CHANGELOG, "0.2.0"), "### Fixed\n- a bug")
        self.assertEqual(release.changelog_section(CHANGELOG, "0.1.0"), "### Added\n- first release")

    def test_missing_version_is_an_error(self):
        with self.assertRaises(release.ReleaseError):
            release.changelog_section(CHANGELOG, "0.3.0")

    def test_empty_section_is_an_error(self):
        with self.assertRaises(release.ReleaseError):
            release.changelog_section("## [0.1.0] - 2026-11-30\n\n## [0.0.1]\n", "0.1.0")


if __name__ == "__main__":
    unittest.main()
