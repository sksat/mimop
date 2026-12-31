#!/usr/bin/env python3
"""Generate the third-party license notices shipped with mimop binaries.

The prebuilt `mimop` CLI archives and the web version statically bundle
third-party Rust crates and npm packages.
Their licenses (MIT, Apache-2.0, BSD, MPL-2.0, ...) require the copyright and
license text, and for MPL-2.0 where to get the source, to go with every copy.
The mimop-cli build adds Rust notices with notalawyer and cli/about.toml.

Subcommands:

  cli OUT   The npm packages of the browser client that `mimop serve` contains.
  web OUT   Rust crates linked into mimop-wasm (web/bindings/Cargo.toml),
            npm production dependencies and bundled firmware.

Web and firmware Rust crates go through cargo-about (about.toml + about.hbs at the repository
root). npm packages come from `pnpm licenses list --prod --json`; a package
whose license is outside the allow-list, or that ships no license file, is an
error, so a release never goes out without a notice it owes.

Requires pnpm with web/ dependencies, plus cargo-about for web. Python 3.11+ stdlib only.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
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
    "ISC",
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
    if not manifest.is_file():
        raise LicenseError(f"missing Cargo manifest: {manifest}")
    result = subprocess.run(
        [
            "cargo", "about", "generate", "--locked",
            *(["--offline"] if os.getenv("CARGO_NET_OFFLINE") == "true" else []),
            "-c", str(REPO / "about.toml"),
            "-m", str(manifest),
            str(REPO / "about.hbs"),
        ],
        capture_output=True,
        text=True,
        cwd=REPO,
    )
    if result.returncode or not result.stdout.strip():
        raise LicenseError(f"cargo-about failed for {manifest}: {result.stderr}")
    return result.stdout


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


def pin_data_notice() -> str:
    """The license of STM32_open_pin_data, from the header of a generated table."""
    header = required_text(REPO / "soc/stm32g071/src/pin_functions.rs").split("\n\n", 1)[0]
    lines = [line.removeprefix("//").removeprefix(" ") for line in header.splitlines()]
    try:
        start = lines.index("BSD 3-Clause License")
    except ValueError:
        raise LicenseError("missing STM32_open_pin_data notice in the pin function table") from None
    return "\n".join(["", "", "", "STM32_open_pin_data (BSD-3-Clause)", "==================================",
                      "", *lines[start:], ""])


def cmd_cli(args) -> int:
    text = (
        "npm packages bundled into the browser client\n"
        + "===========================================\n\n"
        + render_npm(npm_licenses(REPO / "web"))
        + pin_data_notice()
    )
    write(args.out, text)
    return 0


def firmware_files(sdk: pathlib.Path) -> list[pathlib.Path]:
    vendor = REPO / "third_party"
    modules = vendor / "zephyr-modules"
    licenses = sdk / "gnu/arm-zephyr-eabi/share/licenses"
    return [
        vendor / "zephyr/LICENSE",
        modules / "cmsis_6/LICENSE",
        modules / "hal_rpi_pico/LICENSE.TXT",
        modules / "hal_stm32/LICENSE",
        *(modules / f"hal_stm32/stm32cube/{series}/{part}/LICENSE.md"
          for series in ("stm32f4xx", "stm32h7xx") for part in ("drivers", "soc")),
        licenses / "picolibc/COPYING.picolibc",
        licenses / "gcc/COPYING3",
        licenses / "gcc/COPYING.RUNTIME",
    ]


def required_text(path: pathlib.Path) -> str:
    if not path.is_file() or not path.stat().st_size:
        raise LicenseError(f"missing or empty firmware notice input: {path}")
    return path.read_text(encoding="utf-8")


def embassy_report(manifest: pathlib.Path, cache: pathlib.Path | None) -> str:
    if cache is None:
        return cargo_about(manifest)
    key = hashlib.sha256()
    for path in (manifest, manifest.with_name("Cargo.lock"), REPO / "about.toml", REPO / "about.hbs"):
        key.update(required_text(path).encode())
    report = cache / f"{manifest.parents[2].name}-{key.hexdigest()}.txt"
    if report.is_file():
        return required_text(report)
    text = cargo_about(manifest)
    write(str(report), text)
    return text


def firmware_notices(sdk: pathlib.Path, cache: pathlib.Path | None = None) -> str:
    out = ["Zephyr samples and runtime libraries",
           "LicenseRef-picolibc refers to the terms collected in COPYING.picolibc.",
           "libgcc is used under the GCC Runtime Library Exception, version 3.1."]
    for path in firmware_files(sdk):
        label = path.relative_to(REPO if path.is_relative_to(REPO) else sdk)
        out.extend([RULE, str(label), required_text(path)])

    notices = required_text(REPO / "THIRD_PARTY_NOTICES.md")
    game = re.search(r"```text\n(DMA Pico game console.*?)\n```", notices, re.S)
    if not game:
        raise LicenseError("missing GamePico notice in THIRD_PARTY_NOTICES.md")
    pico = re.search(r"```\n(Copyright 2020 \(c\) 2020 Raspberry Pi .*?)\n```", notices, re.S)
    if not pico:
        raise LicenseError("missing pico-sdk notice in THIRD_PARTY_NOTICES.md")
    out.extend([RULE, game[1], "pico-sdk (BSD-3-Clause)", pico[1]])
    example = re.search(r"```text\n(Copyright \(c\) Embassy project contributors.*?)\n```", notices, re.S)
    if not example:
        raise LicenseError("missing Embassy MIT notice in THIRD_PARTY_NOTICES.md")
    out.extend([RULE, "Embassy examples (MIT)", example[1]])
    for board in ("board/nrf52840-dk", "board/blue-pill", "board/nucleo-f411re", "board/nucleo-f446re",
                  "board/nucleo-g071rb", "board/nucleo-h743zi2", "board/nucleo-l476rg",
                  "soc/rp2040"):
        manifest = REPO / board / "tests/firmware-embassy/Cargo.toml"
        out.extend([RULE, str(manifest.relative_to(REPO)), embassy_report(manifest, cache)])
    manifest = REPO / "soc/ch32x035/tests/firmware/Cargo.toml"
    out.extend([RULE, str(manifest.relative_to(REPO)), embassy_report(manifest, cache)])
    return "\n\n".join(out)


def cmd_web(args) -> int:
    sdk = os.getenv("MIMOP_ZEPHYR_SDK") or os.getenv("ZEPHYR_SDK_INSTALL_DIR")
    if not sdk:
        raise LicenseError("set MIMOP_ZEPHYR_SDK to the SDK installed by scripts/zephyr-sdk.sh")
    kernel_license = REPO / "third_party/freertos-kernel/LICENSE.md"
    if not kernel_license.is_file():
        raise LicenseError("FreeRTOS-Kernel submodule missing; run git submodule update --init third_party/freertos-kernel")
    firmware = firmware_notices(pathlib.Path(sdk), args.embassy_cache)
    rust = cargo_about(REPO / "web" / "bindings" / "Cargo.toml")
    npm = render_npm(npm_licenses(REPO / "web"))
    text = (
        rust.rstrip()
        + "\n\n\nnpm packages bundled into the web version\n"
        + "=========================================\n\n"
        + npm
        + "\n\n\nFreeRTOS-Kernel (MIT)\n"
        + "=====================\n\n"
        + kernel_license.read_text(encoding="utf-8")
        + pin_data_notice()
        + "\n\n" + firmware
    )
    write(args.out, text)
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="cmd", required=True)
    for name, func in (("cli", cmd_cli), ("web", cmd_web)):
        p = sub.add_parser(name)
        p.add_argument("out", help="file to write")
        if name == "web":
            p.add_argument("--embassy-cache", type=pathlib.Path, help="cache cargo-about reports for the pinned CI toolchain")
        p.set_defaults(func=func)
    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except LicenseError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
