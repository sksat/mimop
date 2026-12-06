#!/usr/bin/env python3
"""Copy a source tree and move named functions to the end of their file
(or of their enclosing block).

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
        return lines[:start] + lines[end + 1:], lines[start:end + 1], indent, start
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
        for name in names.split(","):
            lines, item, indent, at = cut(lines, name)
            if indent:
                # Inside a block (an impl or a macro body): the first line
                # after the item that closes at the enclosing indentation
                # closes that block, so the item stays a member of it.
                outer = indent[:-4]
                close = next(i for i in range(at, len(lines))
                             if lines[i].startswith(outer + "}"))
                lines = lines[:close] + ["\n"] + item + lines[close:]
            else:
                lines += ["\n"] + item
        path.write_text("".join(lines))
        print(f"moved {names} to the end of {file}")


if __name__ == "__main__":
    main()
