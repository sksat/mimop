"""The English and Japanese READMEs must not drift apart in commands or numbers."""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def commands(text):
    blocks = re.findall(r"```(?:sh|text)\n(.*?)```", text, re.S)
    lines = "\n".join(blocks).splitlines()
    return [line for line in lines if line and not line.startswith("#")]


def table_values(text):
    """Cells of the board, feature, OS and speed tables, without header rows and translated labels."""
    values = []
    for section in text.split("\n## ")[2:6]:
        # The speed table keeps its translated text in the second column.
        label = 1 if re.search(r"^\|.* MHz\) \|", section, re.M) else 0
        body = re.sub(r"^\|.*\|\n\|[-:| ]+\|$", "", section, flags=re.M)
        for row in re.findall(r"^\|(.*)\|$", body, re.M):
            cells = [cell.strip() for cell in row.split("|")]
            values.append(cells[:label] + cells[label + 1 :])
    return values


def relative(text):
    """README.md is also shown on crates.io, so it spells out the URLs that README.ja.md leaves relative."""
    targets = dict(re.findall(r"^\[([\w-]+)\]: (\S+)$", text, re.M))
    text = re.sub(r"\]\[([\w-]+)\]", lambda m: f"]({targets[m[1]]})", text)
    return re.sub(r"https://(github\.com/sksat/mimop/blob|raw\.githubusercontent\.com/sksat/mimop)/main/", "", text)


def links(text):
    # Anchors follow the translated headings.
    text = text.replace("https://mimop.dev/docs/ja/", "https://mimop.dev/docs/")
    return set(re.findall(r"\]\(([^)#][^)]*)\)", text)) - {"README.md", "README.ja.md"}


class ReadmeTranslationTest(unittest.TestCase):
    def setUp(self):
        self.source = (ROOT / "README.md").read_text(encoding="utf-8")
        self.en = relative(self.source)
        self.ja = relative((ROOT / "README.ja.md").read_text(encoding="utf-8"))

    def test_commands_match(self):
        self.assertGreater(len(commands(self.en)), 10)
        self.assertEqual(commands(self.en), commands(self.ja))

    def test_table_values_match(self):
        self.assertGreater(len(table_values(self.en)), 35)
        self.assertEqual(table_values(self.en), table_values(self.ja))

    def test_links_match(self):
        self.assertEqual(links(self.en), links(self.ja))

    def test_packaged_readme_has_no_relative_links(self):
        inline = re.findall(r"\]\(([^)#][^)]*)\)|(?:src|srcset|href)=\"([^\"]*)\"", self.source)
        targets = [a or b for a, b in inline] + re.findall(r"^\[[\w-]+\]: (\S+)$", self.source, re.M)
        self.assertGreater(len(targets), 40)
        self.assertEqual([t for t in targets if not t.startswith("https://")], [])


if __name__ == "__main__":
    unittest.main()
