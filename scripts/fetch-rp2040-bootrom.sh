#!/usr/bin/env bash
# Fetch an official RP2040 mask ROM release image for `--boot rom-flash`.
# The image is never committed or redistributed with essiun; both the release
# ELF and the extracted 16 KiB image are checked against pinned SHA-256 values
# (the image hashes are the KNOWN_RP2040_ROMS table in soc/rp2040/src/bootrom.rs).
set -euo pipefail

readonly base_url=https://github.com/raspberrypi/pico-bootrom-rp2040/releases/download
stepping=b2
out=
accept=false
usage() {
    echo "usage: $0 --accept-mufplib-licence [--stepping b0|b1|b2] [--out PATH]" >&2
}
while (($#)); do
    case "$1" in
        --accept-mufplib-licence) accept=true; shift ;;
        --stepping)
            if (($# < 2)); then usage; exit 2; fi
            stepping=${2,,}; shift 2 ;;
        --out)
            if (($# < 2)) || [[ -z "$2" ]]; then usage; exit 2; fi
            out=$2; shift 2 ;;
        --help|-h) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage; exit 2 ;;
    esac
done
case "$stepping" in
    b0) elf_sha=0a0415656d76479b46daefe7460df2576a18e79cfae29f54b625af178a9e9085
        bin_sha=324ead80e7a859a34b954329637aef6f13c5bdcbf08b58e3f6b0007e7c7b429e ;;
    b1) elf_sha=53b2723b590207c678c5a52c095e9150d2afa60e7f66a1c26d188ff59d29c778
        bin_sha=8e933262ab2faa7b332f7cc5f9feaf50a8c36092977f95f9871344f6366c2a76 ;;
    b2) elf_sha=3a3c4c617d83bc9b910a6fa7bfdffa11ce26ff89370271d861507be821cc49aa
        bin_sha=9c19b46f068c21f90d200c514faad4a0d5cecfc978f155b8c9d25cb6bc2efd81 ;;
    *) echo "unknown stepping: $stepping (expected b0, b1 or b2)" >&2; exit 2 ;;
esac
cat >&2 <<'MSG'
The RP2040 boot ROM contains bootrom/mufplib.S and mufplib-double.S, which Raspberry Pi licenses solely for use on a Raspberry Pi RP2040 device. Copyright owner Mark Owen also offers them under GPLv2. You are responsible for choosing a licence that permits running the image in an emulator, for example obtaining it under GPLv2. The image must not be committed or redistributed with essiun.
MSG
if [[ "$accept" != true ]]; then
    echo "Pass --accept-mufplib-licence to acknowledge this condition." >&2
    exit 2
fi
objcopy=
for tool in arm-none-eabi-objcopy llvm-objcopy; do
    if command -v "$tool" >/dev/null; then objcopy=$tool; break; fi
done
if [[ -z "$objcopy" ]]; then
    echo 'arm-none-eabi-objcopy or llvm-objcopy is required' >&2; exit 2
fi
cache="${XDG_CACHE_HOME:-$HOME/.cache}/essiun"
out=${out:-"$cache/rp2040-bootrom-$stepping.bin"}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl --fail --location --silent --show-error --output "$work/rom.elf" "$base_url/$stepping/$stepping.elf"
printf '%s  %s\n' "$elf_sha" "$work/rom.elf" | sha256sum --check --status || { echo 'release ELF SHA-256 mismatch' >&2; exit 1; }
"$objcopy" -O binary "$work/rom.elf" "$work/rom.bin"
printf '%s  %s\n' "$bin_sha" "$work/rom.bin" | sha256sum --check --status || { echo 'extracted ROM image SHA-256 mismatch' >&2; exit 1; }
mkdir -p "$(dirname "$out")"
cp "$work/rom.bin" "$out"
echo "boot ROM: $out"
echo "SHA-256: $bin_sha"
echo "Use: essiun run FIRMWARE --board pico --boot rom-flash --bootrom $out"
