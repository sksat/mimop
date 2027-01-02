"""The support tables come from docs/support.toml and the support.toml of each chip."""

import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

import support  # noqa: E402

NAMES = """
[[chip]]
id = "a"
file = "a.toml"
[[chip]]
id = "b"
file = "b.toml"
[[column]]
name = "MCU A / B"
short = "A / B"
chips = ["a", "b"]
[[row]]
id = "cpu"
en = "CPU"
[[row]]
id = "dma"
en = "DMA"
[[row]]
id = "can"
en = "CAN"
[[table]]
id = "t"
chips = [["a", "b"]]
[table.feature]
core = { name = "Core", row = "cpu" }
streams = { name = "Streams", row = "dma" }
fifo = { name = "FIFO", row = "dma" }
"""
CHIP_A = """
cpu = "M0"
absent = ["can"]
[t]
core = "full"
streams = "full"
fifo = "missing"
"""
CHIP_B = CHIP_A.replace('fifo = "missing"', 'fifo = "absent"')
DETAIL = "# Family\n\n## Parts of `A`, B\n\n<!-- support:begin t -->\n<!-- support:end -->\n"
CHIP_PAGE = "# A\n\n## Supported features\n\n<!-- support:begin chip:a -->\n<!-- support:end -->\n"
README = "<!-- support:begin matrix -->\n<!-- support:end -->\n"


class SupportTest(unittest.TestCase):
    def load(self, names=NAMES, a=CHIP_A, b=CHIP_B, family=DETAIL):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        (root / "docs/mcu").mkdir(parents=True)
        links = "<!-- support:begin links -->\n<!-- support:end -->\n"
        for path, text in {
            "docs/support.toml": names,
            "docs/mcu.md": "# MCU support\n",
            "docs/mcu/family.md": family,
            "docs/mcu/a.md": CHIP_PAGE,
            "a.toml": a,
            "b.toml": b,
            "README.md": README + links,
            "README.ja.md": README,
        }.items():
            (root / path).write_text(text, encoding="utf-8")
        return support.Support(root)

    def test_tables_are_up_to_date(self):
        for path, text in support.Support().render().items():
            with self.subTest(path=path):
                current = (ROOT / path).read_text(encoding="utf-8")
                self.assertEqual(current, text, "run python3 scripts/support.py")

    def test_total(self):
        cases = {
            ("full", "full"): "full",
            ("full", "missing"): "partial",
            ("full", "partial"): "partial",
            ("missing", "missing"): "missing",
            ("missing", "absent"): "missing",
            ("full", "absent"): "full",
            ("absent", "absent"): "absent",
            (): "absent",
        }
        for statuses, expected in cases.items():
            with self.subTest(statuses=statuses):
                self.assertEqual(support.total(statuses), expected)

    def test_one_gap_makes_the_readme_cell_partial(self):
        out = self.load().render()
        self.assertIn("| DMA | [🟡 / ✅](docs/mcu/family.md#parts-of-a-b) |", out["README.ja.md"])
        self.assertIn("| CPU | M0 |", out["README.md"])
        self.assertIn("| CAN | · |", out["README.md"])
        self.assertIn("| FIFO | ❌ / · |", out["docs/mcu/family.md"])
        self.assertIn(f"[support-family-parts-of-a-b]: {support.URL}docs/mcu/family.md#parts-of-a-b", out["README.md"])

    def test_the_page_of_a_chip_lists_its_features(self):
        names = NAMES.replace(
            'streams = { name = "Streams", row = "dma" }',
            'streams = { name = "[Streams](docs/mcu/family.md#parts-of-a-b)", row = "dma", note = "See [B](docs/b.md)" }',
        )
        a = CHIP_A.replace('streams = "full"', 'streams = { status = "partial", note = "Two of them" }')
        text = self.load(names, a.replace('fifo = "missing"', 'fifo = "absent"')).render()["docs/mcu/a.md"]
        self.assertIn("| **[Parts of `A`, B](family.md#parts-of-a-b)** | | |", text)
        self.assertIn("| [Streams](family.md#parts-of-a-b) | 🟡 | See [B](../b.md) Two of them |", text)
        self.assertNotIn("FIFO", text)

    def test_boards(self):
        loaded = self.load()
        for name, parts in {"x": ["LED", "USB"], "y": ["LED", "Flash"]}.items():
            (loaded.root / "board" / name).mkdir(parents=True)
            (loaded.root / "board" / name / "support.toml").write_text(
                f'name = "Board {name}"\n'
                + "".join(f'[[part]]\nname = "{p}"\nstatus = "partial"\ndetails = "[more](docs/b.md)"\n' for p in parts)
            )
        (loaded.root / "docs/boards").mkdir()
        page = loaded.root / "docs/boards/all.md"
        page.write_text("".join(f"<!-- support:begin {n} -->\n<!-- support:end -->\n" for n in ("board:x", "boards:x,y")))
        text = loaded.render()["docs/boards/all.md"]
        self.assertIn("| LED | 🟡 | [more](../b.md) |", text)
        self.assertIn("| Part | [Board x](x.md) | [Board y](y.md) |", text)
        self.assertIn("| Flash | · | 🟡 |", text)

    def test_every_table_needs_one_place(self):
        for family, message in (("# Family\n", "no page has t"), (DETAIL * 2, "t is on two pages")):
            with self.subTest(message=message), self.assertRaises(support.SupportError) as caught:
                self.load(family=family).render()
            self.assertIn(message, str(caught.exception))

    def test_mistakes_are_errors(self):
        cases = {
            "a: t.fifo has no status": {"a": CHIP_A.replace('fifo = "missing"\n', "")},
            "a: t.fifo has the unknown status 'works'": {"a": CHIP_A.replace("missing", "works")},
            "a: t.extra is not in docs/support.toml": {"a": CHIP_A + 'extra = "full"\n'},
            "a: nothing says whether it has can": {"a": CHIP_A.replace('"can"', "")},
            "a: absent lists dma": {"a": CHIP_A.replace('"can"', '"can", "dma"')},
            "docs/support.toml: t.fifo: unknown row ['x']": {
                "names": NAMES.replace('"FIFO", row = "dma"', '"FIFO", row = "x"')
            },
        }
        for message, files in cases.items():
            with self.subTest(message=message), self.assertRaises(support.SupportError) as caught:
                self.load(**files)
            self.assertIn(message, str(caught.exception))


if __name__ == "__main__":
    unittest.main()
