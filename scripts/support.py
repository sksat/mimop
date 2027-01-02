#!/usr/bin/env python3
"""Write the support tables of README.md, README.ja.md and of the pages below docs/.

docs/support.toml names the features. support*.toml in each SoC crate says how far
a chip gets with them. A README cell is the sum of its features, so it cannot claim
more than the MCU pages. A page takes a table with `<!-- support:begin <table> -->`, and
everything about one chip with `<!-- support:begin chip:<chip> -->`.

board/<board>/support.toml lists the parts around the MCU. `board:<board>` is the table of
one board, and `boards:<board>,<board>` compares several.

    python3 scripts/support.py           rewrite the tables
    python3 scripts/support.py --check   fail when a table is out of date
"""

import posixpath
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

    def chip_table(self, chip, places, page):
        """Every feature the chip has, in the order of docs/support.toml. Tables of the page itself are left out."""
        lines = ["| | | Details |", "|---|:-:|---|"]
        for table in self.tables:
            path, heading = places.get(table["id"], (None, None))
            features = [
                (feature, spec)
                for feature, spec in table["feature"].items()
                if self.entry(chip, table["id"], feature).get("status", "absent") != "absent"
            ]
            if path == page or not features:
                continue
            if heading:
                lines.append(f"| **[{heading}]({path}#{anchor(heading)})** | | |")
            for feature, spec in features:
                notes = (spec.get("note"), self.entry(chip, table["id"], feature).get("note"))
                mark = MARKS[self.status(chip, table, feature)]
                lines.append(f"| {spec['name']} | {mark} | {' '.join(n for n in notes if n)} |")
        return "\n".join(line.replace("|  |", "| |") for line in lines)

    def board(self, name):
        data = self.load(f"board/{name}/support.toml")
        for part in data["part"]:
            if part.get("status") not in ("full", "partial", "missing"):
                raise SupportError(f"{name}: {part.get('name')} has the unknown status {part.get('status')!r}")
        return data

    def board_table(self, name):
        rows = [f"| {p['name']} | {MARKS[p['status']]} | {p.get('details', '')} |" for p in self.board(name)["part"]]
        return "\n".join(["| Part | | Details |", "|---|:-:|---|", *rows]).replace("|  |", "| |")

    def board_comparison(self, names):
        boards = [self.board(n) for n in names]
        marks = [{p["name"]: MARKS[p["status"]] for p in b["part"]} for b in boards]
        links = [f"[{b['name']}](docs/boards/{n}.md)" for n, b in zip(names, boards)]
        lines = ["| Part | " + " | ".join(links) + " |", "|---" + "|:-:" * len(names) + "|"]
        for part in dict.fromkeys(p["name"] for b in boards for p in b["part"]):
            lines.append(f"| {part} | " + " | ".join(m.get(part, MARKS["absent"]) for m in marks) + " |")
        return "\n".join(lines)

    def table_for(self, name, places, page):
        kind, _, which = name.partition(":")
        if kind == "chip":
            return self.chip_table(which, places, page)
        if kind == "board":
            return self.board_table(which)
        if kind == "boards":
            return self.board_comparison(which.split(","))
        return self.detail_table(name)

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
            name = "support-" + anchor(posixpath.basename(target).replace(".md#", "-"))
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
        folder = self.root / "docs"
        pages = {
            path.relative_to(self.root).as_posix(): path.read_text(encoding="utf-8")
            for path in [folder / "mcu.md", *(p for d in ("mcu", "boards") for p in sorted((folder / d).glob("*.md")))]
        }
        places, markers = {}, {page: [] for page in pages}
        for page, text in pages.items():
            heading = ""
            for line in text.splitlines():
                if line.startswith("#"):
                    heading = line.lstrip("# ")
                elif m := re.fullmatch(r"<!-- support:begin (\S+) -->", line):
                    markers[page].append(m[1])
                    if m[1] in places:
                        raise SupportError(f"{m[1]} is on two pages")
                    places[m[1]] = (page, heading)
        for table in self.tables:
            if not table.get("optional") and table["id"] not in places:
                raise SupportError(f"no page has {table['id']}")
        anchors = {name: f"{page}#{anchor(heading)}" for name, (page, heading) in places.items()}
        out = {}
        for page, text in pages.items():
            out[page] = fill(text, {n: relative(self.table_for(n, places, page), page) for n in markers[page]})
        for path, language in (("README.md", "en"), ("README.ja.md", "ja")):
            matrix, links = self.readme_matrix(language, anchors)
            text = (self.root / path).read_text(encoding="utf-8")
            out[path] = fill(text, {"matrix": matrix, "links": links})
        return out


def relative(block, page):
    """Links in the data start at the root of the repository."""

    def link(m):
        path, _, fragment = m[1].partition("#")
        path = "" if path == page else posixpath.relpath(path, posixpath.dirname(page))
        return f"]({path}{'#' + fragment if fragment else ''})"

    return re.sub(r"\]\((?!\w+:|#)([^)]+)\)", link, block)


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
