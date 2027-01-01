#!/usr/bin/env python3
"""Release helper for the mimop workspace (Python 3 stdlib only).

Subcommands:

  version               Print the (single) version of the publishable crates.
  order                 Print the crates.io publish order (one crate per line).
  check-tag TAG         Fail unless TAG == "v<workspace version>".
  lint                  Check crates.io metadata of every publishable crate.
  check-package         Run `cargo package --list` for every publishable crate
                        and fail if a package would ship anything outside the
                        allow-list (src/, README.md, LICENSE, manifests).
  changelog VERSION     Print the CHANGELOG.md section of VERSION (release notes).
  publish [--execute]   Publish every publishable crate in order, skipping
                        versions already on crates.io (so a failed release can
                        be resumed by re-running) and retrying failures
                        (--retries / --retry-wait). Without --execute it only
                        prints what it would do.

See docs/RELEASING.md for how this is wired into .github/workflows/release.yml.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

# crates.io category slugs used (or reasonably usable) by this workspace.
# The full list lives at https://crates.io/category_slugs; keep this a strict
# subset so a typo is caught before `cargo publish` rejects it.
KNOWN_CATEGORIES = {
    "command-line-utilities",
    "development-tools",
    "development-tools::debugging",
    "development-tools::testing",
    "embedded",
    "emulators",
    "hardware-support",
    "simulation",
    "wasm",
}

REQUIRED_FIELDS = ("description", "license", "repository", "readme", "documentation")

KEYWORD_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_+-]{0,19}$")

# Files a published mimop crate may contain. Tests, benches and fixtures are
# deliberately kept out: they reference firmware sources across crate
# boundaries (../../rp-common/tests/firmware/...) and include third-party
# pico-sdk excerpts (see THIRD_PARTY_NOTICES.md), neither of which belongs in
# a crates.io package.
ALLOWED_PACKAGE_FILE = re.compile(
    r"^(Cargo\.toml|Cargo\.toml\.orig|Cargo\.lock|\.cargo_vcs_info\.json"
    # src/**/*.js: JavaScript the embedded scenario engine loads with
    # include_str! (mimop-scenario-ts), so it is source, not a fixture.
    r"|README\.md|LICENSE|src/.+\.(?:rs|js))$"
)
REQUIRED_PACKAGE_FILES = ("LICENSE", "README.md")

TAG_RE = re.compile(r"^(?:refs/tags/)?v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$")


class ReleaseError(Exception):
    pass


# --- pure logic (unit-tested in scripts/tests/test_release.py) -------------


def is_publishable(package: dict) -> bool:
    # cargo metadata: publish == null -> any registry; [] -> publish = false.
    return package.get("publish") is None or "crates-io" in package["publish"]


def publish_order(packages: list[dict]) -> list[str]:
    """Topological publish order of the publishable workspace crates.

    Crates are grouped by dependency depth (leaves first) and sorted by name
    inside a group, so the order is deterministic and independent of the
    input order. Path-only dev-dependencies do not constrain the order (cargo
    strips them when packaging). A dev-dependency that carries a version
    requirement stays in the uploaded manifest, and crates.io requires it to
    exist, so it is ordered like a normal dependency and must be publishable.
    A publishable crate may not depend on an unpublishable one.
    """
    by_name = {p["name"]: p for p in packages}
    publishable = {p["name"] for p in packages if is_publishable(p)}

    deps: dict[str, set[str]] = {}
    for name in sorted(publishable):
        edges = set()
        for d in by_name[name]["dependencies"]:
            if d["name"] not in by_name or d["name"] == name:
                continue  # external crate
            if d["name"] not in publishable:
                path_only = d.get("req") in (None, "*")
                if d.get("kind") == "dev" and path_only:
                    continue
                raise ReleaseError(
                    f"{name} depends on {d['name']} (kind={d.get('kind') or 'normal'}), "
                    "which has publish = false; drop the `version` from a dev-dependency "
                    "or make the dependency publishable"
                )
            if d.get("kind") == "dev" and d.get("req") in (None, "*"):
                continue  # path-only dev-dependency: cargo strips it
            edges.add(d["name"])
        deps[name] = edges

    depth: dict[str, int] = {}
    visiting: set[str] = set()

    def visit(name: str) -> int:
        if name in depth:
            return depth[name]
        if name in visiting:
            raise ReleaseError(f"dependency cycle through {name}")
        visiting.add(name)
        d = 1 + max((visit(x) for x in deps[name]), default=-1)
        visiting.discard(name)
        depth[name] = d
        return d

    for name in deps:
        visit(name)
    return sorted(deps, key=lambda n: (depth[n], n))


def check_tag(tag: str, version: str) -> None:
    m = TAG_RE.match(tag)
    if not m:
        raise ReleaseError(f"tag {tag!r} is not of the form v<MAJOR>.<MINOR>.<PATCH>")
    if m.group(1) != version:
        raise ReleaseError(f"tag {tag!r} does not match workspace version {version}")


def workspace_version(packages: list[dict]) -> str:
    versions = {p["version"] for p in packages if is_publishable(p)}
    if len(versions) != 1:
        raise ReleaseError(f"publishable crates disagree on version: {sorted(versions)}")
    return versions.pop()


def lint_metadata(package: dict) -> list[str]:
    name = package["name"]
    problems = []
    for field in REQUIRED_FIELDS:
        if not package.get(field):
            problems.append(f"{name}: missing `{field}`")
    keywords = package.get("keywords") or []
    if len(keywords) > 5:
        problems.append(f"{name}: {len(keywords)} keywords (crates.io allows at most 5)")
    for kw in keywords:
        if not KEYWORD_RE.match(kw):
            problems.append(f"{name}: invalid keyword {kw!r}")
    categories = package.get("categories") or []
    if len(categories) > 5:
        problems.append(f"{name}: {len(categories)} categories (crates.io allows at most 5)")
    for cat in categories:
        if cat not in KNOWN_CATEGORIES:
            problems.append(f"{name}: unknown crates.io category {cat!r}")
    return problems


ROOT = Path(__file__).resolve().parents[1]
WEB_UI_FILES = {"web-ui/index.html", "web-ui/THIRD-PARTY-LICENSES.txt"}


def check_package_files(name: str, files: list[str]) -> list[str]:
    assets = ()
    crate = name.removeprefix("mimop-")
    if (ROOT / "board" / crate / "board.toml").is_file():
        assets = ("board.toml", "board.svg", "src/generated.rs")
    elif (ROOT / "soc" / crate / "pads.toml").is_file():
        assets = ("pads.toml",)
    elif name == "mimop":
        assets = ("src/nucleo-64.toml", "src/rails.toml")
    problems = [
        f"{name}: unexpected file in package: {f}"
        for f in files
        if not ALLOWED_PACKAGE_FILE.match(f)
        and f not in assets
        and not (name == "mimop-cli" and re.fullmatch(
            r"about\.toml|build\.rs|web-ui/(?:index\.html|THIRD-PARTY-LICENSES\.txt|firmware/manifest\.json|favicon\.(?:svg|ico)|apple-touch-icon\.png"
            r"|assets/[\w.-]+\.(?:js|css|svg|png|ttf|woff2))", f))
    ]
    required_files = REQUIRED_PACKAGE_FILES + (("about.toml",) if name == "mimop-cli" else ())
    for required in required_files + assets:
        if required not in files:
            problems.append(f"{name}: package is missing {required}")
    return problems


def sparse_index_path(name: str) -> str:
    n = name.lower()
    if len(n) <= 2:
        return f"{len(n)}/{n}"
    if len(n) == 3:
        return f"3/{n[0]}/{n}"
    return f"{n[0:2]}/{n[2:4]}/{n}"


def parse_index_versions(body: str) -> set[str]:
    return {json.loads(line)["vers"] for line in body.splitlines() if line.strip()}


def changelog_section(text: str, version: str) -> str:
    """Body of the `## [VERSION] ...` section of a Keep a Changelog file."""
    lines = text.splitlines()
    heading = re.compile(r"^## \[" + re.escape(version) + r"\]")
    for i, line in enumerate(lines):
        if heading.match(line):
            body = []
            for rest in lines[i + 1 :]:
                if rest.startswith("## ") or re.match(r"^\[[^\]]+\]: ", rest):
                    break
                body.append(rest)
            section = "\n".join(body).strip()
            if not section:
                raise ReleaseError(f"CHANGELOG section for {version} is empty")
            return section
    raise ReleaseError(f"CHANGELOG has no section for {version}")


def check_publishable_checkout(version: str, tags: set[str], web_ui: set[str], cli_changes: str) -> None:
    """crates.io versions cannot be replaced, so refuse a checkout that differs
    from the released one."""
    if f"v{version}" not in tags:
        raise ReleaseError(f"HEAD is not tagged v{version}")
    if web_ui != WEB_UI_FILES:
        raise ReleaseError("cli/web-ui has no browser client (see docs/RELEASING.md)")
    if cli_changes:
        raise ReleaseError(f"cli/ has uncommitted changes:\n{cli_changes}")


def publish_command(name: str, *, no_verify: bool) -> list[str]:
    cmd = ["cargo", "publish", "--locked"]
    if no_verify:
        cmd.append("--no-verify")
    if name == "mimop-cli":
        # Cargo takes the git-ignored web-ui/ for uncommitted changes.
        # check_publishable_checkout looks for real ones.
        cmd.append("--allow-dirty")
    return [*cmd, "-p", name]


def crates_before(order: list[str], stop: str | None) -> list[str]:
    if stop is None:
        return order
    if stop not in order:
        raise ReleaseError(f"{stop} is not a published crate")
    return order[: order.index(stop)]


def publish_all(order, is_published, run, sleep, *, retries, retry_wait, delay):
    """Publish `order` one crate at a time.

    Crates whose version is already on the registry are skipped, so a release
    can be resumed by re-running. A failed `cargo publish` is retried up to
    `retries` times, `retry_wait` seconds apart: crates.io accepts 5 new crate
    names at once and then one every 10 minutes.
    """
    for name in order:
        if is_published(name):
            print(f"skip {name}: this version is already on crates.io")
            continue
        for attempt in range(retries + 1):
            if run(name):
                break
            if is_published(name):  # published although cargo reported failure
                break
            if attempt == retries:
                raise ReleaseError(f"publishing {name} failed after {retries + 1} attempt(s)")
            print(f"publishing {name} failed; retrying in {retry_wait:.0f}s", flush=True)
            sleep(retry_wait)
        sleep(delay)


# --- I/O ------------------------------------------------------------------


def cargo_metadata() -> list[dict]:
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return json.loads(out)["packages"]


def published_versions(name: str) -> set[str]:
    url = f"https://index.crates.io/{sparse_index_path(name)}"
    req = urllib.request.Request(url, headers={"User-Agent": "mimop-release-script"})
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            return parse_index_versions(resp.read().decode())
    except urllib.error.HTTPError as e:
        if e.code in (403, 404):  # not published yet
            return set()
        raise


def cmd_version(_args) -> int:
    print(workspace_version(cargo_metadata()))
    return 0


def cmd_order(_args) -> int:
    print("\n".join(publish_order(cargo_metadata())))
    return 0


def cmd_check_tag(args) -> int:
    check_tag(args.tag, workspace_version(cargo_metadata()))
    print(f"tag {args.tag} matches the workspace version")
    return 0


def cmd_lint(_args) -> int:
    packages = cargo_metadata()
    problems = [p for pkg in packages if is_publishable(pkg) for p in lint_metadata(pkg)]
    publish_order(packages)  # also validates the dependency graph
    for p in problems:
        print(p, file=sys.stderr)
    return 1 if problems else 0


def cmd_check_package(args) -> int:
    problems = []
    for name in publish_order(cargo_metadata()):
        files = subprocess.run(
            ["cargo", "package", "--list", "--allow-dirty", "-p", name],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.split()
        problems += check_package_files(name, files)
        if name == "mimop-cli" and args.require_web_ui and not WEB_UI_FILES.issubset(files):
            problems.append("mimop-cli: no browser client in web-ui/ (scripts/stage-web.py)")
        print(f"{name}: {len(files)} files")
    for p in problems:
        print(p, file=sys.stderr)
    return 1 if problems else 0


def cmd_changelog(args) -> int:
    with open(args.file, encoding="utf-8") as f:
        print(changelog_section(f.read(), args.version))
    return 0


def tags_at_head() -> set[str]:
    out = subprocess.run(
        ["git", "tag", "--points-at", "HEAD"], check=True, capture_output=True, text=True
    ).stdout
    return set(out.split())


def cli_changes() -> str:
    return subprocess.run(
        ["git", "status", "--porcelain", "--", "cli"], check=True, capture_output=True, text=True, cwd=ROOT
    ).stdout.rstrip()


def staged_web_ui() -> set[str]:
    return {f for f in WEB_UI_FILES if (ROOT / "cli" / f).is_file()}


def cmd_publish(args) -> int:
    packages = cargo_metadata()
    version = workspace_version(packages)
    order = crates_before(publish_order(packages), args.before)
    if args.execute:
        check_publishable_checkout(version, tags_at_head(), staged_web_ui(), cli_changes())

    def is_published(name: str) -> bool:
        return version in published_versions(name)

    def run(name: str) -> bool:
        cmd = publish_command(name, no_verify=args.no_verify)
        if not args.execute:
            print("would run:", " ".join(cmd))
            return True
        print("running:", " ".join(cmd), flush=True)
        return subprocess.run(cmd).returncode == 0

    publish_all(
        order,
        is_published,
        run,
        time.sleep,
        retries=args.retries,
        retry_wait=args.retry_wait,
        delay=args.delay if args.execute else 0,
    )
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="cmd", required=True)
    sub.add_parser("version").set_defaults(func=cmd_version)
    sub.add_parser("order").set_defaults(func=cmd_order)
    p = sub.add_parser("check-tag")
    p.add_argument("tag")
    p.set_defaults(func=cmd_check_tag)
    sub.add_parser("lint").set_defaults(func=cmd_lint)
    p = sub.add_parser("check-package")
    p.add_argument("--require-web-ui", action="store_true")
    p.set_defaults(func=cmd_check_package)
    p = sub.add_parser("changelog")
    p.add_argument("version")
    p.add_argument("--file", default="CHANGELOG.md")
    p.set_defaults(func=cmd_changelog)
    p = sub.add_parser("publish")
    p.add_argument("--execute", action="store_true", help="actually run cargo publish")
    p.add_argument("--before", metavar="CRATE", help="stop before this crate")
    p.add_argument("--delay", type=float, default=5.0, help="seconds between publishes")
    p.add_argument("--retries", type=int, default=9, help="retries per crate on failure")
    p.add_argument("--retry-wait", type=float, default=615.0, help="seconds between retries")
    p.add_argument(
        "--no-verify",
        action="store_true",
        help="skip cargo's verify build (the release workflow already ran it for the tag)",
    )
    p.set_defaults(func=cmd_publish)
    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except ReleaseError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
