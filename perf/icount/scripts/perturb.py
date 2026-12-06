#!/usr/bin/env python3
"""Copy a source tree and move named functions to the end of their file.

The fused loops' generated code was found to depend on the order in which
functions are defined (DESIGN.md §10.13): rustc emits a codegen unit's
functions in definition order and LLVM's inlining and register allocation
follow it. A behaviour-preserving reorder is therefore a probe for that
sensitivity: run the Callgrind gate on the original and on the perturbed
copy and compare. A structure that is insensitive keeps Ir within the gate
tolerance.

usage: perturb.py SRC_TREE OUT_TREE FILE:FN[,FN...] [FILE:FN...]

FILE is relative to the tree. A function is located by its `fn NAME` line
(any visibility, any indentation, so items inside a macro body work too)
together with the doc comments and attributes directly above it, and ends
at the first line that closes its brace at the same indentation. Missing
functions are an error so a stale probe fails loudly.
"""
import re
import shutil
import sys
from pathlib import Path


def cut(lines, name):
    pat = re.compile(rf"^(\s*)(pub(\([^)]*\))?\s+)?(const\s+)?(unsafe\s+)?fn\s+{re.escape(name)}\b")
    for i, line in enumerate(lines):
        m = pat.match(line)
        if not m:
            continue
        indent = m.group(1)
        start = i
        while start > 0 and re.match(rf"^{indent}(///|#\[|//)", lines[start - 1]):
            start -= 1
        end = i
        while lines[end].rstrip("\n") != f"{indent}}}":
            end += 1
            if end == len(lines):
                sys.exit(f"{name}: no closing brace at indentation {len(indent)}")
        return lines[:start] + lines[end + 1:], lines[start:end + 1], indent
    sys.exit(f"{name}: not found")


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    src, out = Path(sys.argv[1]), Path(sys.argv[2])
    if out.exists():
        shutil.rmtree(out)
    shutil.copytree(src, out, symlinks=True,
                    ignore=shutil.ignore_patterns("target", "node_modules", ".git"))
    for spec in sys.argv[3:]:
        file, _, names = spec.partition(":")
        path = out / file
        lines = path.read_text().splitlines(keepends=True)
        moved = []
        indent = ""
        for name in names.split(","):
            lines, item, indent = cut(lines, name)
            moved.append(item)
        if indent:
            # Inside a block (e.g. a macro body): insert before the block's
            # closing brace, i.e. the last line indented less than the items.
            outer = indent[:-4]
            close = max(i for i, l in enumerate(lines)
                        if l.startswith(outer + "}"))
            tail = [l for item in moved for l in ["\n"] + item]
            lines = lines[:close] + tail + lines[close:]
        else:
            for item in moved:
                lines += ["\n"] + item
        path.write_text("".join(lines))
        print(f"moved {names} to the end of {file}")


if __name__ == "__main__":
    main()
