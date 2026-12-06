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
at the first line that closes its brace at the same indentation; the span
must also balance its braces there. Missing, duplicated or ambiguous
functions are an error so a stale probe fails loudly.
"""
import re
import shutil
import sys
from pathlib import Path


def cut(lines, name):
    pat = re.compile(rf"^(\s*)(pub(\([^)]*\))?\s+)?(const\s+)?(unsafe\s+)?fn\s+{re.escape(name)}\b")
    hits = [i for i, line in enumerate(lines) if pat.match(line)]
    if not hits:
        sys.exit(f"{name}: not found")
    if len(hits) > 1:
        sys.exit(f"{name}: defined {len(hits)} times; the probe would move the wrong one")
    i = hits[0]
    indent = pat.match(lines[i]).group(1)
    start = i
    while start > 0 and re.match(rf"^{indent}(///|#\[|//)", lines[start - 1]):
        start -= 1
    above = lines[start - 1].rstrip() if start > 0 else ""
    if above.endswith("]") or above.endswith(")]") or above.endswith(","):
        sys.exit(f"{name}: the line above looks like the tail of a multi-line attribute")
    end = i
    while lines[end].rstrip("\n") != f"{indent}}}":
        end += 1
        if end == len(lines):
            sys.exit(f"{name}: no closing brace at indentation {len(indent)}")
    # Cross-check the indentation rule with brace balance so a one-line
    # item or a brace followed by a comment cannot silently drag the
    # following items along.
    depth = 0
    for k in range(i, end + 1):
        code = lines[k].split("//", 1)[0]
        depth += code.count("{") - code.count("}")
        if depth == 0 and "{" in "".join(lines[i:k + 1]):
            if k != end:
                sys.exit(f"{name}: braces balance at line {k + 1}, before the closing "
                         f"line {end + 1}; refusing to move an ambiguous span")
            break
    return lines[:start] + lines[end + 1:], lines[start:end + 1], indent, start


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
