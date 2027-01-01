"""A README cell must not promise more than docs/mcu.md lists for the same function."""

import re
import unittest
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OTHER = "Other functions"

MCUS = {
    "RP2040": "RP2040",
    "RP2350": "RP2350",
    "G071": "STM32 G071",
    "F103": "STM32 F103",
    "F411 / F446": "STM32 F411 / F446",
    "L476": "STM32 L476",
    "H743 / H753": "STM32 H743 / H753",
}
# Tables whose only status column belongs to the MCU of the section.
SECTIONS = {
    "RP2350 RISC-V": "RP2350",
    "Security on the RP2350": "RP2350",
    "CH32X035": "CH32X035",
    "nRF52840": "nRF52840",
}
# README rows for functions in docs/mcu.md. Anything else counts as OTHER.
ROWS = [
    (r"^USB host", "USB host"),
    (r"^USB PD", "USB PD"),
    (r"USB device|^USB isochronous|^USB DMA", "USB device"),
    (r"^SPI\b(?!.*FIFO)", "SPI"),
    (r"^I2S", "I2S"),
    (r"^I2C|^TWI", "I2C"),
    (r"^UART|^USART", "UART"),
    (r"^CAN", "CAN"),
    (r"^Ethernet", "Ethernet"),
    (r"^GPIO", "GPIO"),
    (r"^(Slave modes|Complementary|LPTIM|HRTIM|TIM|PWM)", "Timer / PWM"),
    (r"^(Injected|Analog watchdog|Discontinuous|Oversampling|Differential|Dual mode|ADC)", "ADC"),
    (r"^DAC", "DAC"),
    (r"^(Comparators|Operational)", "Comparator, op-amp"),
    (r"^DMA", "DMA"),
    (r"^PIO", "PIO"),
    (r"^RAMECC", "RAMECC"),
    (r"^RTC", "RTC"),
    (r"^CRC", "CRC unit"),
    (r"^(QUADSPI|QSPI|External memory)", "External memory (QUADSPI, FMC)"),
    (r"^SDIO", "SDIO / SDMMC"),
    (r"^Radio", "Radio (BLE, BLE Coded, Nordic, IEEE 802.15.4)"),
    (r"^Trace \(", "Trace (ITM, ETM)"),
    (r"^probe-rs", "probe-rs"),
    (r"^GDB", "GDB"),
    (r"atchdog$", "Watchdog"),
]
SECTION_ROWS = {
    "USB device": "USB device",
    "Flash on the STM32": "Flash controller",
    "Deep sleep on the RP2040 and RP2350": "Deep sleep",
    "GPIO": "GPIO",
    "DMA and PIO": "DMA",
}


def cells(line):
    return [c.strip() for c in line.strip().strip("|").split("|")]


def is_rule(line):
    return re.fullmatch(r"\|[-:| ]+\|", line) is not None


def readme_matrix(text):
    table = text.split("## MCU features")[1].split("\n\n")[1].splitlines()
    mcus = cells(table[0])[1:]
    rows = {}
    for line in table[2:]:
        name, *values = cells(line)
        rows[re.sub(r"\[([^]]*)\]\S*", r"\1", name)] = dict(zip(mcus, values, strict=True))
    return rows


def partial_functions(text):
    """(README row, MCU) -> functions that docs/mcu.md marks as partial or missing."""
    found = defaultdict(list)
    section, columns, previous = "", [], ""
    for line in text.splitlines():
        if line.startswith("#"):
            section, columns = line.strip("# "), []
        elif is_rule(line):
            columns = [MCUS.get(re.sub(r" \(.*", "", c)) for c in cells(previous)]
            if not any(columns) and section in SECTIONS:
                columns = [None, SECTIONS[section]]
        elif line.startswith("|"):
            name, *_ = values = cells(line)
            name = re.sub(r"\[([^]]*)\]\([^)]*\)", r"\1", name)
            row = SECTION_ROWS.get(section) or next((r for p, r in ROWS if re.search(p, name)), OTHER)
            for mcu, value in zip(columns, values):
                if mcu and re.search("[🟡❌]", value):
                    found[row, mcu].append(name)
        previous = line
    return found


class SupportMatrixTest(unittest.TestCase):
    def setUp(self):
        self.matrix = readme_matrix((ROOT / "README.md").read_text(encoding="utf-8"))
        self.partial = partial_functions((ROOT / "docs/mcu.md").read_text(encoding="utf-8"))

    def test_rows_exist(self):
        targets = {row for _, row in ROWS} | set(SECTION_ROWS.values()) | {OTHER}
        self.assertEqual(targets - set(self.matrix), set())
        self.assertGreater(len(self.partial), 40)

    def test_supported_cells_have_no_partial_function(self):
        wrong = {
            f"{row}, {mcu}": names
            for (row, mcu), names in self.partial.items()
            if not re.search("[🟡❌]", self.matrix[row][mcu])
        }
        self.assertEqual(wrong, {})

    def test_other_functions_match(self):
        for mcu, value in self.matrix[OTHER].items():
            with self.subTest(mcu=mcu):
                self.assertEqual("✅" not in value, bool(self.partial[OTHER, mcu]))


if __name__ == "__main__":
    unittest.main()
