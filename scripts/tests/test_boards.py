"""The generator must reject wiring that a fixed constructor cannot model."""
import sys
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import boards  # noqa: E402


class BoardWiring(unittest.TestCase):
    def test_fixed_wiring(self):
        # UM1724, sections 6.4, 6.5 and 6.8 (clock, LEDs and USART).
        path = ROOT / "board/nucleo-f411re/board.toml"
        for key, old, new in [
            ("leds", "active_low = false", "active_low = true"),
            ("buttons", 'pull = "up"', 'pull = "none"'),
            ("serial_bridge", 'rx = "PA3"', 'rx = "PA4"'),
            ("clocks", "8000000", "4000000"),
        ]:
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, f"board.toml: electrical.{key}"):
                boards.validate_wiring(path, tomllib.loads(path.read_text().replace(old, new)))
