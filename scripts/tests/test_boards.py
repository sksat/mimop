"""The generator must reject wiring that a fixed constructor cannot model."""
import sys
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import boards  # noqa: E402


class BoardWiring(unittest.TestCase):
    def test_unknown_mcu(self):
        path = ROOT / "board/pico/board.toml"
        board = tomllib.loads(path.read_text())
        board["identity"]["mcu"] = "typo"
        with self.assertRaises(ValueError) as error:
            boards.expand(path, board)
        for word in [str(path), "typo", "rp2040", "stm32f411re"]:
            self.assertIn(word, str(error.exception))

    def test_signal_names(self):
        path = ROOT / "board/arduino-uno/board.toml"
        for name in ["bad name", "D13/SCK", ""]:
            board = tomllib.loads(path.read_text())
            label = next(iter(board["electrical"]["aliases"]))
            board["electrical"]["aliases"][label].append(name)
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "invalid signal name"):
                boards.expand(path, board)

    def test_fixed_wiring(self):
        # UM1724, sections 6.4, 6.5 and 6.8 (clock, LEDs and USART).
        path = ROOT / "board/nucleo-f411re/board.toml"
        for key, old, new in [
            ("leds", 'signal = "PA5"', 'signal = "PA5", active_low = true'),
            ("buttons", 'pull = "up"', 'pull = "none"'),
            ("serial_bridge", 'rx = "PA3"', 'rx = "PA4"'),
            ("clocks", "8_000_000", "4000000"),
        ]:
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, f"board.toml: electrical.{key}"):
                board = tomllib.loads(path.read_text().replace(old, new))
                boards.expand(path, board)
                boards.validate_wiring(path, board)
