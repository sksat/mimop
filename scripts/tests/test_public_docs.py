"""Public crate entry points and package metadata."""
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class PublicDocs(unittest.TestCase):
    def test_crate_introductions(self):
        for member in tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["members"]:
            directory = ROOT / member
            with self.subTest(member=member):
                manifest = tomllib.loads((directory / "Cargo.toml").read_text())
                description = manifest["package"]["description"]
                self.assertFalse(description.startswith("This crate "))
                self.assertFalse(description.endswith("."))
                self.assertTrue((directory / "src/lib.rs").read_text().startswith("//! "))

    def test_no_milestones(self):
        for path in ROOT.glob("**/src/**/*.rs"):
            if {"target", "third_party", "node_modules", "tests", "examples"} & set(path.parts):
                continue
            docs = "\n".join(line for line in path.read_text().splitlines()
                             if line.lstrip().startswith(("///", "//!")))
            self.assertNotRegex(docs, r"\b(?:Phase [A-Z]\b|Steps? \d|step F\d|[Pp]hase \d|(?:UI|R|S)-\d)", str(path))
