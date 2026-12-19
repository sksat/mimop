#!/usr/bin/env bash
# Install the Zephyr SDK release that the Zephyr test layer builds with
# (cli/tests/zephyr.rs): the minimal bundle plus the arm-zephyr-eabi GNU
# toolchain, verified against pinned SHA-256 values.
set -euo pipefail

version=1.0.1
out=
usage() { echo "usage: $0 [--out DIR]" >&2; }
while (($#)); do
    case "$1" in
        --out)
            if (($# < 2)) || [[ -z "$2" ]]; then usage; exit 2; fi
            out=$2; shift 2 ;;
        --help|-h) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage; exit 2 ;;
    esac
done
case "$(uname -m)" in
    x86_64)
        arch=x86_64
        minimal_sha=ca9bc0ff66fafca1dac9d592a36d953cf16d096a9d09b1c0357f021cf9f6a7eb
        arm_sha=21b85981cb5a1818d9bc53d82af80f208946ec038b982ff1907287572ed3a634 ;;
    aarch64|arm64)
        arch=aarch64
        minimal_sha=d79c5bfc68e679488659bea289a4026e52a64f03338875c8c9c850fff13cee30
        arm_sha=b9805b691f2f0a8926c92694cae378d05ba07b76abca745e216fcc52753cc4d6 ;;
    *) echo "unsupported host architecture: $(uname -m)" >&2; exit 2 ;;
esac
[[ "$(uname -s)" == Linux ]] || { echo "only Linux hosts are supported" >&2; exit 2; }
out=${out:-"${XDG_CACHE_HOME:-$HOME/.cache}/essiun/zephyr-sdk-$version"}
if [[ -x "$out/gnu/arm-zephyr-eabi/bin/arm-zephyr-eabi-gcc" && "$(cat "$out/sdk_version" 2>/dev/null)" == "$version" ]]; then
    echo "export ESSIUN_ZEPHYR_SDK=$out"
    exit 0
fi
base=https://github.com/zephyrproject-rtos/sdk-ng/releases/download/v$version
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch() {
    curl --fail --location --silent --show-error --output "$work/$1" "$base/$1"
    printf '%s  %s\n' "$2" "$work/$1" | sha256sum --check --status || { echo "$1: SHA-256 mismatch" >&2; exit 1; }
}
minimal=zephyr-sdk-${version}_linux-${arch}_minimal.tar.xz
arm=toolchain_gnu_linux-${arch}_arm-zephyr-eabi.tar.xz
fetch "$minimal" "$minimal_sha"
fetch "$arm" "$arm_sha"
mkdir -p "$work/root"
tar -xJf "$work/$minimal" -C "$work/root"
mkdir -p "$work/root/zephyr-sdk-$version/gnu"
tar -xJf "$work/$arm" -C "$work/root/zephyr-sdk-$version/gnu"
mkdir -p "$(dirname "$out")"
rm -rf "$out"
mv "$work/root/zephyr-sdk-$version" "$out"
echo "export ESSIUN_ZEPHYR_SDK=$out"
