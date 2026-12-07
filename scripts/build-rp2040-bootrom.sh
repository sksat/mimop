#!/usr/bin/env bash
set -euo pipefail

readonly revision=ef22cd8ede5bc007f81d7f2416b48db90f313434
readonly sdk_revision=26653ea8
readonly archive_name=gcc-arm-none-eabi-9-2020-q2-update-x86_64-linux.tar.bz2
readonly archive_sha=5adc2ee03904571c2de79d5cfc0f7fe2a5c5f54f44da5b645c17ee57b217f11f
readonly archive_md5=2b9eeccc33470f9d3cda26983b9d2dc6
readonly archive_url=https://developer.arm.com/-/media/Files/downloads/gnu-rm/9-2020q2/gcc-arm-none-eabi-9-2020-q2-update-x86_64-linux.tar.bz2
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
out="$repo/target/bootrom/rp2040-b2-src.bin"
accept=false
download=false
usage() {
    echo "usage: $0 --accept-mufplib-licence [--out PATH] [--download-toolchain]" >&2
}
while (($#)); do
    case "$1" in
        --accept-mufplib-licence) accept=true; shift ;;
        --download-toolchain) download=true; shift ;;
        --out)
            if (($# < 2)) || [[ -z "$2" ]]; then usage; exit 2; fi
            out=$2; shift 2 ;;
        --help|-h) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage; exit 2 ;;
    esac
done
cat >&2 <<'MSG'
bootrom/mufplib.S and mufplib-double.S are licensed by Raspberry Pi solely for use on a Raspberry Pi RP2040 device. Copyright owner Mark Owen also offers them under GPLv2. You are responsible for choosing a licence that permits running the image in an emulator, for example obtaining it under GPLv2. The resulting image must not be committed or redistributed with essiun.
MSG
if [[ "$accept" != true ]]; then
    echo "Pass --accept-mufplib-licence to acknowledge this condition." >&2
    exit 2
fi
if [[ "$download" == true ]]; then
    if [[ -n "${ARM_GCC9_ROOT:-}" ]]; then
        echo "choose ARM_GCC9_ROOT or --download-toolchain, not both" >&2; exit 2
    fi
    cache="${XDG_CACHE_HOME:-$HOME/.cache}/essiun"
    mkdir -p "$cache"
    archive="$cache/$archive_name"
    if [[ ! -f "$archive" ]]; then
        curl --fail --location --output "$archive.part" "$archive_url"
        mv "$archive.part" "$archive"
    fi
    printf '%s  %s\n' "$archive_sha" "$archive" | sha256sum --check --status || { echo 'toolchain SHA-256 mismatch' >&2; exit 1; }
    printf '%s  %s\n' "$archive_md5" "$archive" | md5sum --check --status || { echo 'toolchain MD5 mismatch' >&2; exit 1; }
    ARM_GCC9_ROOT="$cache/gcc-arm-none-eabi-9-2020-q2-update"
    if [[ ! -x "$ARM_GCC9_ROOT/bin/arm-none-eabi-gcc" ]]; then
        tar -xjf "$archive" -C "$cache"
    fi
fi
if [[ -z "${ARM_GCC9_ROOT:-}" ]]; then
    echo 'set ARM_GCC9_ROOT to GNU Arm Embedded 9-2020-q2-update, or pass --download-toolchain' >&2
    exit 2
fi
gcc="$ARM_GCC9_ROOT/bin/arm-none-eabi-gcc"
if [[ ! -x "$gcc" || "$("$gcc" -dumpversion)" != 9.3.1 ]]; then
    echo 'arm-none-eabi-gcc must be GNU Arm Embedded 9.3.1' >&2
    exit 1
fi
export PATH="$ARM_GCC9_ROOT/bin:$PATH"
source_dir="$repo/third_party/pico-bootrom-rp2040"
if [[ ! -e "$source_dir/.git" || "$(git -C "$source_dir" rev-parse HEAD)" != "$revision" ]]; then
    echo "pico-bootrom-rp2040 submodule is not at pinned B2 revision $revision; run: git submodule update --init third_party/pico-bootrom-rp2040" >&2
    exit 1
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git clone --quiet --no-hardlinks "$source_dir" "$work/src"
git -C "$work/src" checkout --quiet "$revision"
if [[ "$(git -C "$work/src" rev-parse HEAD)" != "$revision" ]]; then
    echo 'cloned source revision mismatch' >&2; exit 1
fi
if git -C "$repo/third_party/pico-sdk" cat-file -e "$sdk_revision^{commit}" 2>/dev/null; then
    git -C "$work/src" -c "submodule.pico_sdk.url=$repo/third_party/pico-sdk" submodule update --init --reference "$repo/third_party/pico-sdk"
else
    git -C "$work/src" submodule update --init
fi
if [[ "$(git -C "$work/src/pico_sdk" rev-parse HEAD)" != "$sdk_revision"* ]]; then
    echo 'nested pico_sdk revision mismatch' >&2; exit 1
fi
cmake -S "$work/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Debug -DPICO_TOOLCHAIN_PATH="$ARM_GCC9_ROOT" -DCMAKE_C_COMPILER="$gcc" -DCMAKE_ASM_COMPILER="$gcc"
cmake --build "$work/build" --target bootrom -j 4
image="$work/build/bootrom.bin"
size=$(wc -c < "$image")
if [[ "$size" -gt 16384 ]]; then
    echo "boot ROM size is $size bytes; the mask ROM is 16384" >&2; exit 1
fi
mkdir -p "$(dirname "$out")"
cp "$image" "$out"
# The linker stops at the last used byte; the 16 KiB ROM window reads the rest as zero.
truncate -s 16384 "$out"
hash=$(sha256sum "$out" | cut -d ' ' -f 1)
echo "boot ROM: $out"
echo "SHA-256: $hash"
if grep -Fq "\"$hash\"" "$repo/soc/rp2040/src/bootrom.rs"; then
    echo 'Hash matches the known RP2040 ROM table.'
else
    echo 'Hash is not in the known RP2040 ROM table. A source build differs from a chip dump (GIT_REV, DMB encodings; see the upstream README), so record it as a separate source-build entry in soc/rp2040/src/bootrom.rs only after an independent build reproduces the same SHA-256.'
fi
