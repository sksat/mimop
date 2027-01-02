"""Links, anchors and install paths in the documents must exist."""

import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REPOSITORY = "https://github.com/sksat/mimop/blob/main/"


def prose(path):
    return re.sub(r"```.*?```", "", path.read_text(encoding="utf-8"), flags=re.S)


def slug(heading):
    heading = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", heading)
    heading = re.sub(r"[`*]", "", heading).strip().lower()
    return re.sub(r"[^\w\- ]", "", heading).replace(" ", "-")


def anchors(path):
    text = prose(path)
    return {slug(h) for h in re.findall(r"^#+ (.*)$", text, re.M)} | set(
        re.findall(r'<a id="([^"]+)"', text)
    )


class DocumentTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        files = subprocess.check_output(["git", "ls-files", "*.md"], cwd=ROOT, text=True)
        cls.documents = [ROOT / name for name in files.splitlines()]

    def test_links_resolve(self):
        broken = []
        for document in self.documents:
            for link in re.findall(r"(?:\]\(|^\[[^\]]+\]: )([^) \n]+)", prose(document), re.M):
                base = ROOT if link.startswith(REPOSITORY) else document.parent
                link = link.removeprefix(REPOSITORY)
                if re.match(r"\w+:", link):
                    continue
                name, _, anchor = link.partition("#")
                target = base / name if name else document
                if not target.exists() or (
                    anchor and target.suffix == ".md" and anchor not in anchors(target)
                ):
                    broken.append(f"{document.relative_to(ROOT)}: {link}")
        self.assertEqual(broken, [])

    def test_reference_links_are_defined(self):
        wrong = []
        for document in self.documents:
            text = re.sub(r"`[^`\n]*`", "", prose(document))
            defined = re.findall(r"^\[([^\]]+)\]: \S", text, re.M)
            used = set(re.findall(r"\]\[([^\]]+)\]", text))
            wrong += [f"{document.relative_to(ROOT)}: [{name}]" for name in used - set(defined)]
        self.assertEqual(wrong, [])

    def test_install_paths_are_packages(self):
        paths = [
            path
            for document in self.documents
            for path in re.findall(r"cargo install --path (\S+)", document.read_text("utf-8"))
        ]
        self.assertTrue(paths)
        for path in paths:
            self.assertTrue((ROOT / path / "Cargo.toml").is_file(), path)


if __name__ == "__main__":
    unittest.main()
