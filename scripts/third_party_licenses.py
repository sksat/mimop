#!/usr/bin/env python3
"""Generate the third-party license notices shipped with essiun binaries.

The prebuilt `essiun` CLI archives and the web version statically bundle
third-party code (Rust crates, and for the web version also npm packages).
Their licenses (MIT, Apache-2.0, BSD, MPL-2.0, ...) require the copyright and
license text, and for MPL-2.0 where to get the source, to go with every copy.
This script writes that file.

Subcommands:

  cli OUT   Rust crates linked into the `essiun` binary (cli/Cargo.toml).
  web OUT   Rust crates linked into essiun-wasm (web/bindings/Cargo.toml) and
            the npm production dependencies bundled by Vite (web/).

Rust crates go through cargo-about (about.toml + about.hbs at the repository
root). npm packages come from `pnpm licenses list --prod --json`; a package
whose license is outside the allow-list, or that ships no license file, is an
error, so a release never goes out without a notice it owes.

Requires cargo-about (and pnpm for `web`). Python 3.11+ stdlib only.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import re
import subprocess
import sys
import tomllib

REPO = pathlib.Path(__file__).resolve().parent.parent

# Must equal `[licenses] allow` in deny.toml and `accepted` in about.toml
# (scripts/tests/test_third_party_licenses.py checks this).
ALLOWED_LICENSES = {
    "MIT",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "0BSD",
    "Zlib",
    "Unicode-3.0",
    "BSL-1.0",
    "Unlicense",
    "MPL-2.0",
}

LICENSE_FILE_RE = re.compile(r"^(licen[cs]e|copying|notice)([.-].*)?$", re.IGNORECASE)

RULE = "=" * 80


class LicenseError(Exception):
    pass


# --- pure logic (unit-tested in scripts/tests/test_third_party_licenses.py) -


def license_file_names(names: list[str]) -> list[str]:
    return sorted(n for n in names if LICENSE_FILE_RE.match(n))


def read_allow_list(path: pathlib.Path, key: str) -> set[str]:
    with open(path, "rb") as f:
        data = tomllib.load(f)
    if key in data:
        return set(data[key])
    for value in data.values():
        if isinstance(value, dict) and key in value:
            return set(value[key])
    raise LicenseError(f"{path}: no `{key}` list")


def license_choice(expression: str) -> str | None:
    """The allowed license to take from an SPDX id or a disjunctive `(A OR B)` expression."""
    if expression in ALLOWED_LICENSES:
        return expression
    inner = expression[1:-1] if expression.startswith("(") and expression.endswith(")") else expression
    if " AND " in inner or "(" in inner:
        return None
    allowed = [a.strip() for a in inner.split(" OR ") if a.strip() in ALLOWED_LICENSES]
    # Prefer a permissive alternative over MPL-2.0, whose notice must also point at the source.
    allowed.sort(key=lambda a: a == "MPL-2.0")
    return allowed[0] if allowed else None


def render_npm(listing: dict) -> str:
    """Render `pnpm licenses list --json` output with full license texts."""
    entries = []
    for expression, packages in listing.items():
        license_id = license_choice(expression)
        if license_id is None:
            names = ", ".join(p["name"] for p in packages)
            raise LicenseError(f"npm license {expression!r} is not allowed ({names})")
        for p in packages:
            for version, path in zip(p["versions"], p["paths"]):
                entries.append((p["name"], version, license_id, p.get("homepage"), path))

    out = []
    for name, version, license_id, homepage, path in sorted(entries):
        d = pathlib.Path(path)
        files = license_file_names([f.name for f in d.iterdir() if f.is_file()])
        if not files:
            raise LicenseError(f"npm package {name} {version} ships no license file ({d})")
        out.append(RULE)
        out.append(f"{name} {version}")
        out.append(f"License: {license_id}")
        out.append(f"Source: https://www.npmjs.com/package/{name}/v/{version}")
        if homepage:
            out.append(f"Homepage: {homepage}")
        for fname in files:
            out.append("-" * 80)
            out.append((d / fname).read_text(encoding="utf-8", errors="replace").rstrip())
        out.append("")
    return "\n".join(out) + "\n"


# --- I/O ------------------------------------------------------------------


def cargo_about(manifest: pathlib.Path) -> str:
    return subprocess.run(
        [
            "cargo", "about", "generate", "--locked",
            "-c", str(REPO / "about.toml"),
            "-m", str(manifest),
            str(REPO / "about.hbs"),
        ],
        check=True,
        capture_output=True,
        text=True,
        cwd=REPO,
    ).stdout


def npm_licenses(web_dir: pathlib.Path) -> dict:
    out = subprocess.run(
        ["pnpm", "licenses", "list", "--prod", "--json"],
        check=True,
        capture_output=True,
        text=True,
        cwd=web_dir,
    ).stdout
    return json.loads(out)


def write(out: str, text: str) -> None:
    path = pathlib.Path(out)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def cmd_cli(args) -> int:
    text = cargo_about(REPO / "cli" / "Cargo.toml")
    write(args.out, text)
    return 0


def cmd_web(args) -> int:
    rust = cargo_about(REPO / "web" / "bindings" / "Cargo.toml")
    npm = render_npm(npm_licenses(REPO / "web"))
    kernel_license = REPO / "third_party/freertos-kernel/LICENSE.md"
    if not kernel_license.is_file():
        raise LicenseError("FreeRTOS-Kernel submodule missing; run git submodule update --init third_party/freertos-kernel")
    text = (
        rust.rstrip()
        + "\n\n\nnpm packages bundled into the web version\n"
        + "=========================================\n\n"
        + npm
        + "\n\n\nFreeRTOS-Kernel (MIT)\n"
        + "=====================\n\n"
        + kernel_license.read_text(encoding="utf-8")
    )
    write(args.out, text)
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="cmd", required=True)
    for name, func in (("cli", cmd_cli), ("web", cmd_web)):
        p = sub.add_parser(name)
        p.add_argument("out", help="file to write")
        p.set_defaults(func=func)
    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except LicenseError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
