#!/usr/bin/env bash
# Fetch a pinned RP2350 mask ROM release asset.
set -euo pipefail

revision=a4
out=
usage() { echo "usage: $0 [--revision a2|a3|a4] [--out PATH]" >&2; }
while (($#)); do
    case "$1" in
        --revision)
            if (($# < 2)); then usage; exit 2; fi
            revision=${2,,}; shift 2 ;;
        --out)
            if (($# < 2)) || [[ -z "$2" ]]; then usage; exit 2; fi
            out=$2; shift 2 ;;
        --help|-h) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage; exit 2 ;;
    esac
done
case "$revision" in
    a2) bin_sha=196c503fbb17b2ad21a1f496574786af698f9376af9a5f79e5e75293c9e12191 ;;
    a3) bin_sha=da42e8038df6c4b10c5b399283ff378212eefa9fdaa71238c8692c60ee5e148c ;;
    a4) bin_sha=c5f9c48c6539f043c423344a53ceaea3774dd1e4c337af49da741a5d259c84bc ;;
    *) echo "unknown revision: $revision (expected a2, a3 or a4)" >&2; exit 2 ;;
esac
cat >&2 <<'MSG'
RP2350 boot ROM attribution: Copyright 2020 (c) 2020 Raspberry Pi (Trading) Ltd.
The pico-bootrom-rp2350 repository and its pico-sdk, armulet and sweet-b submodules are BSD-3-Clause licensed (sweet-b: Copyright (c) 2020 Western Digital Corporation or its affiliates). See THIRD_PARTY_NOTICES.md for the full notice. The ROM image is not redistributed with mimop.
MSG
out=${out:-"${XDG_CACHE_HOME:-$HOME/.cache}/mimop/rp2350-bootrom-$revision.bin"}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl --retry 5 --retry-all-errors --fail --location --silent --show-error --output "$work/bootrom-combined.bin" "https://github.com/raspberrypi/pico-bootrom-rp2350/releases/download/${revision^^}/bootrom-combined.bin"
printf '%s  %s\n' "$bin_sha" "$work/bootrom-combined.bin" | sha256sum --check --status || { echo 'release ROM SHA-256 mismatch' >&2; exit 1; }
mkdir -p "$(dirname "$out")"
cp "$work/bootrom-combined.bin" "$out"
echo "boot ROM: $out"
echo "SHA-256: $bin_sha"
echo "mimop run FIRMWARE --board pico2 --boot rom-flash --bootrom $out"
