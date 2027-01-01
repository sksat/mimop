#!/usr/bin/env python3
"""Write the support tables of README.md, README.ja.md and docs/mcu.md.

docs/support.toml names the features. support*.toml in each SoC crate says how far
a chip gets with them. A README cell is the sum of its features, so it cannot claim
more than docs/mcu.md.

    python3 scripts/support.py           rewrite the tables
    python3 scripts/support.py --check   fail when a table is out of date
"""

import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
URL = "https://github.com/sksat/mimop/blob/main/"
MARKS = {"full": "✅", "partial": "🟡", "missing": "❌", "absent": "·"}


class SupportError(Exception):
    pass


def anchor(heading):
    """The anchor GitHub gives a heading."""
    text = re.sub(r"\[([^]]*)\]\([^)]*\)", r"\1", heading.strip("# ").lower())
    return re.sub(r"[^\w\- ]", "", text).replace(" ", "-")


def total(statuses):
    present = [s for s in statuses if s != "absent"]
    if not present:
        return "absent"
    return present[0] if len(set(present)) == 1 else "partial"


class Support:
    def __init__(self, root=ROOT):
        self.root = root
        names = self.load("docs/support.toml")
        self.columns = names["column"]
        self.rows = names["row"]
        self.tables = names["table"]
        self.chips = {c["id"]: self.load(c["file"]) for c in names["chip"]}
        self.column_of = {tuple(c["chips"]): c for c in self.columns}
        self.validate()

    def load(self, path):
        return tomllib.loads((self.root / path).read_text(encoding="utf-8"))

    def entry(self, chip, table, feature):
        value = self.chips[chip].get(table, {}).get(feature, {})
        return {"status": value} if isinstance(value, str) else value

    def validate(self):
        errors = []
        rows = {r["id"] for r in self.rows}
        known = {}
        for table in self.tables:
            members = {c for columns in table["chips"] for c in columns}
            for feature, spec in table["feature"].items():
                where = f"docs/support.toml: {table['id']}.{feature}"
                known[table["id"], feature] = spec
                if unknown := set(self.rows_of(spec)) - rows:
                    errors.append(f"{where}: unknown row {sorted(unknown)}")
                if not self.rows_of(spec) and "sum" not in spec:
                    errors.append(f"{where}: needs a row")
                if "sum" in spec or table.get("optional"):
                    continue
                for chip in members:
                    if not self.entry(chip, table["id"], feature):
                        errors.append(f"{chip}: {table['id']}.{feature} has no status")
        for chip, data in self.chips.items():
            for table, features in data.items():
                if not isinstance(features, dict):
                    continue
                for feature in features:
                    spec = known.get((table, feature))
                    status = self.entry(chip, table, feature).get("status")
                    if spec is None or "sum" in spec:
                        errors.append(f"{chip}: {table}.{feature} is not in docs/support.toml")
                    elif status not in MARKS:
                        errors.append(f"{chip}: {table}.{feature} has the unknown status {status!r}")
            covered = {row for row in rows if self.members(chip, row)}
            absent = set(data.get("absent", []))
            for row in sorted(rows - covered - absent):
                errors.append(f"{chip}: nothing says whether it has {row}")
            for row in sorted(absent - (rows - covered)):
                errors.append(f"{chip}: absent lists {row}, which is unknown or has features")
        if errors:
            raise SupportError("\n".join(errors))

    @staticmethod
    def rows_of(spec):
        row = spec.get("row", [])
        return [row] if isinstance(row, str) else row

    def members(self, chip, row):
        """The features of a chip that count towards a README row."""
        return [
            (table, feature, self.entry(chip, table["id"], feature)["status"])
            for table in self.tables
            for feature, spec in table["feature"].items()
            if row in self.rows_of(spec) and "status" in self.entry(chip, table["id"], feature)
        ]

    def status(self, chip, table, feature):
        source = table["feature"][feature].get("sum")
        if source is None:
            return self.entry(chip, table["id"], feature)["status"]
        return total(self.entry(chip, source, f).get("status", "absent") for f in self.table(source)["feature"])

    def table(self, name):
        return next(t for t in self.tables if t["id"] == name)

    def detail_table(self, name):
        table = self.table(name)
        headers = table.get("headers") or [self.column_of[tuple(c)]["short"] for c in table["chips"]]
        inline = table.get("inline_notes", False)
        details = not inline and "details" in table
        lines = [
            "| " + " | ".join([table.get("first", ""), *headers, *([table["details"]] if details else [])]) + " |",
            "|---" + "|:-:" * (0 if inline else len(headers)) + "|---" * (len(headers) if inline else details) + "|",
        ]
        for feature, spec in table["feature"].items():
            cells, notes = [spec["name"]], [spec.get("note", "")]
            for chips in table["chips"]:
                marks = [MARKS[self.status(c, table, feature)] for c in chips]
                mark = marks[0] if len(set(marks)) == 1 else " / ".join(marks)
                note = self.entry(chips[0], name, feature).get("note", "")
                cells.append(f"{mark} {note}".strip() if inline else mark)
                notes.append("" if inline else note)
            if details:
                cells.append(" ".join(n for n in notes if n))
            lines.append("| " + " | ".join(cells) + " |")
        return "\n".join(line.replace("|  |", "| |") for line in lines)

    def readme_matrix(self, language, anchors):
        lines = [
            "| | " + " | ".join(c["name"] for c in self.columns) + " |",
            "|---" + "|:-:" * len(self.columns) + "|",
        ]
        targets = {}

        def link(text, target):
            if language == "ja":
                return f"[{text}]({target})"
            name = "support-" + anchor(target.split("#")[-1])
            targets[name] = URL + target
            return f"[{text}][{name}]"

        for row in self.rows:
            name = row.get(language, row["en"])
            cells = [link(name, row["link"]) if "link" in row else name]
            for column in self.columns:
                members = [self.members(c, row["id"]) for c in column["chips"]]
                states = [total(s for *_, s in m) for m in members]
                marks = [MARKS[s] for s in states]
                cell = marks[0] if len(set(marks)) == 1 else " / ".join(marks)
                if gap := next((x for m in members for x in m if x[2] in ("partial", "missing")), None):
                    table, feature, _ = gap
                    target = table["feature"][feature].get("link") or anchors.get(table["id"])
                    cell = link(cell, target) if target else cell
                if row["id"] == "cpu":
                    text = self.chips[column["chips"][0]]["cpu"]
                    cell = text if states[0] == "full" else f"{text} {cell}"
                cells.append(cell)
            lines.append("| " + " | ".join(cells) + " |")
        return "\n".join(lines), "\n".join(f"[{n}]: {t}" for n, t in sorted(targets.items()))

    def render(self):
        """Path -> text with every generated part replaced."""
        detail = (self.root / "docs/mcu.md").read_text(encoding="utf-8")
        anchors, heading = {}, ""
        for line in detail.splitlines():
            if line.startswith("#"):
                heading = line
            elif m := re.fullmatch(r"<!-- support:begin (\S+) -->", line):
                anchors[m[1]] = "docs/mcu.md#" + anchor(heading)
        blocks = {name: self.detail_table(name) for name in anchors}
        for table in self.tables:
            if not table.get("optional") and table["id"] not in anchors:
                raise SupportError(f"docs/mcu.md has no place for {table['id']}")
        out = {"docs/mcu.md": fill(detail, blocks)}
        for path, language in (("README.md", "en"), ("README.ja.md", "ja")):
            matrix, links = self.readme_matrix(language, anchors)
            text = (self.root / path).read_text(encoding="utf-8")
            out[path] = fill(text, {"matrix": matrix, "links": links})
        return out


def fill(text, blocks):
    def body(m):
        if m[1] not in blocks:
            raise SupportError(f"unknown support table {m[1]}")
        return f"<!-- support:begin {m[1]} -->\n{blocks[m[1]]}\n<!-- support:end -->"

    return re.sub(r"<!-- support:begin (\S+) -->\n.*?<!-- support:end -->", body, text, flags=re.S)


def main(arguments):
    try:
        rendered = Support().render()
    except SupportError as error:
        print(error, file=sys.stderr)
        return 1
    stale = [p for p, text in rendered.items() if (ROOT / p).read_text(encoding="utf-8") != text]
    if arguments == ["--check"]:
        if stale:
            print(f"out of date: {', '.join(stale)}. Run python3 scripts/support.py", file=sys.stderr)
        return bool(stale)
    for path in stale:
        (ROOT / path).write_text(rendered[path], encoding="utf-8")
        print(f"wrote {path}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
