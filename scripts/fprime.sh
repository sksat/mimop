#!/usr/bin/env bash
set -euo pipefail

# fprime-zephyr-reference 1d195c63b7f01cea135af24c03cd4bd3c0eb6868 pins and
# tests this pair. No F Prime release matches a fprime-zephyr commit:
# fprime-zephyr needs nasa/fprime#6326, which v4.4.2 lacks.
# The only nested submodule is googletest, unused by the firmware build.
fprime_sha=6d76adb952ebc56b4c74e629dd9ac8cfa21b8e3b
zephyr_sha=a421b9919341ebb5dbd88e26a9cf3c2571166363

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
out=${out:-"${XDG_CACHE_HOME:-$HOME/.cache}/essiun/fprime-${fprime_sha:0:12}-${zephyr_sha:0:12}"}
while [[ "$out" == */ && "$out" != / ]]; do out=${out%/}; done

leftovers=()
for dir in "$out".tmp.*; do
    if [[ -d "$dir" ]]; then leftovers+=("$dir"); fi
done
if ((${#leftovers[@]})); then
    printf 'Staging directories from an interrupted or concurrent run can be deleted when no other run is active: %s\n' "${leftovers[*]}" >&2
fi

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR
git_safe() {
    git --no-optional-locks -c core.hooksPath=/dev/null "$@"
}

check_tree() {
    local dir=$1 sha=$2 head status
    if [[ ! -d "$dir/.git" ]] || ! head=$(git_safe -C "$dir" rev-parse HEAD); then
        echo "$dir: missing checkout" >&2
        return 1
    fi
    if [[ "$head" != "$sha" ]]; then
        echo "$dir: HEAD is $head, expected $sha" >&2
        return 1
    fi
    status=$(git_safe -C "$dir" status --porcelain --ignored --untracked-files=all) || return 1
    if [[ -n "$status" ]]; then
        printf '%s has local changes:\n%s\n' "$dir" "$status" >&2
        return 1
    fi
}

fetch() {
    local dir=$1 url=$2 sha=$3
    git_safe init --template= -- "$dir"
    git_safe -C "$dir" remote add origin "$url"
    git_safe -C "$dir" -c transfer.fsckObjects=true fetch --no-tags --depth 1 origin "$sha"
    git_safe -C "$dir" checkout --detach FETCH_HEAD
    check_tree "$dir" "$sha"
}

if [[ -L "$out" || ( -e "$out" && ! -d "$out" ) ]]; then
    echo "$out: expected a directory" >&2
    exit 1
fi
if [[ -d "$out" && -n "$(ls -A -- "$out")" ]]; then
    check_tree "$out/fprime" "$fprime_sha"
    check_tree "$out/fprime-zephyr" "$zephyr_sha"
else
    mkdir -p -- "$(dirname -- "$out")"
    work=$(mktemp -d -- "$out.tmp.XXXXXXXX")
    trap 'rm -rf -- "$work"' EXIT
    fetch "$work/fprime" https://github.com/nasa/fprime.git "$fprime_sha" >&2
    fetch "$work/fprime-zephyr" https://github.com/fprime-community/fprime-zephyr.git "$zephyr_sha" >&2
    mv -T -- "$work" "$out"
    trap - EXIT
fi
echo "export ESSIUN_FPRIME=$out"
