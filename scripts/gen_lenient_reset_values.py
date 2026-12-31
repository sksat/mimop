#!/usr/bin/env python3
"""Generate nonzero reset-value tables for lenient, unmodelled MMIO registers."""

import argparse
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

PICO_SDK_COMMIT = "079c6f39023649b154152db30f1d781e884879bc"
CMSIS_SVD_STM32_COMMIT = "e79021accd49bf19bd0b16065f5471fb073ff3ac"

RP_HEADERS = {
    "rp2040": {
        "adc.h": ["ADC"],
        "busctrl.h": ["BUSCTRL"],
        "clocks.h": ["CLOCKS"],
        "dma.h": ["DMA"],
        "i2c.h": ["I2C0", "I2C1"],
        "io_bank0.h": ["IO_BANK0"],
        "io_qspi.h": ["IO_QSPI"],
        "pads_bank0.h": ["PADS_BANK0"],
        "pads_qspi.h": ["PADS_QSPI"],
        "pio.h": ["PIO0", "PIO1"],
        "pll.h": ["PLL_SYS", "PLL_USB"],
        "psm.h": ["PSM"],
        "pwm.h": ["PWM"],
        "resets.h": ["RESETS"],
        "rosc.h": ["ROSC"],
        "rtc.h": ["RTC"],
        "spi.h": ["SPI0", "SPI1"],
        "ssi.h": ["XIP_SSI"],
        "syscfg.h": ["SYSCFG"],
        "sysinfo.h": ["SYSINFO"],
        "tbman.h": ["TBMAN"],
        "timer.h": ["TIMER"],
        "uart.h": ["UART0", "UART1"],
        "usb.h": ["USBCTRL_REGS"],
        "usb_device_dpram.h": ["USBCTRL_DPRAM"],
        "vreg_and_chip_reset.h": ["VREG_AND_CHIP_RESET"],
        "watchdog.h": ["WATCHDOG"],
        "xip.h": ["XIP_CTRL"],
        "xosc.h": ["XOSC"],
    },
    "rp2350": {
        "accessctrl.h": ["ACCESSCTRL"],
        "adc.h": ["ADC"],
        "bootram.h": ["BOOTRAM"],
        "busctrl.h": ["BUSCTRL"],
        "clocks.h": ["CLOCKS"],
        "coresight_trace.h": ["CORESIGHT_TRACE"],
        "dma.h": ["DMA"],
        "glitch_detector.h": ["GLITCH_DETECTOR"],
        "hstx_ctrl.h": ["HSTX_CTRL"],
        "hstx_fifo.h": ["HSTX_FIFO"],
        "i2c.h": ["I2C0", "I2C1"],
        "io_bank0.h": ["IO_BANK0"],
        "io_qspi.h": ["IO_QSPI"],
        "otp.h": ["OTP"],
        "pads_bank0.h": ["PADS_BANK0"],
        "pads_qspi.h": ["PADS_QSPI"],
        "pio.h": ["PIO0", "PIO1", "PIO2"],
        "pll.h": ["PLL_SYS", "PLL_USB"],
        "powman.h": ["POWMAN"],
        "psm.h": ["PSM"],
        "pwm.h": ["PWM"],
        "qmi.h": ["XIP_QMI"],
        "resets.h": ["RESETS"],
        "rosc.h": ["ROSC"],
        "sha256.h": ["SHA256"],
        "spi.h": ["SPI0", "SPI1"],
        "syscfg.h": ["SYSCFG"],
        "sysinfo.h": ["SYSINFO"],
        "tbman.h": ["TBMAN"],
        "ticks.h": ["TICKS"],
        "timer.h": ["TIMER0", "TIMER1"],
        "trng.h": ["TRNG"],
        "uart.h": ["UART0", "UART1"],
        "usb.h": ["USBCTRL_REGS"],
        "usb_device_dpram.h": ["USBCTRL_DPRAM"],
        "watchdog.h": ["WATCHDOG"],
        "xip.h": ["XIP_CTRL"],
        "xip_aux.h": ["XIP_AUX"],
        "xosc.h": ["XOSC"],
    },
}

RP_WITHOUT_REGISTER_HEADERS = {
    "rp2040": {"XIP_AUX"},
    "rp2350": {
        "CORESIGHT_PERIPH",
        "CORESIGHT_AHB_AP_CORE1",
        "CORESIGHT_TPIU",
        "DFT",
        "OTP_DATA",
        "OTP_DATA_RAW",
        "OTP_DATA_GUARDED",
        "OTP_DATA_RAW_GUARDED",
    },
}

DEFINE_RE = re.compile(r"^[ \t]*#[ \t]*define[ \t]+([A-Za-z_]\w*)[ \t]+(.*?)[ \t]*$")
WRAPPED_HEX_RE = re.compile(r"_u\((0[xX][0-9a-fA-F]+)\)")
BARE_HEX_RE = re.compile(r"0[xX][0-9a-fA-F]+")
SLAVE_RE = re.compile(
    r"PeripheralSlave\s*\{\s*"
    r"name:\s*\"([^\"]+)\",\s*"
    r"base:\s*(0x[0-9a-fA-F_]+),\s*"
    r"size:\s*([^,]+),\s*"
    r"aliases:\s*(true|false),\s*"
    r"\}",
    re.DOTALL,
)


def rust_int(text):
    return int(text.strip().replace("_", ""), 0)


def parse_slaves(path, addressmap):
    slaves = {}
    source = path.read_text(encoding="utf-8")
    # Resolve the shared USB constants from the same SDK as the register headers.
    if "crate::sysctrl::USB_" in source:
        bases = dict(
            match.groups()
            for line in addressmap.read_text(encoding="utf-8").splitlines()
            if (match := DEFINE_RE.match(line))
        )
        for region in ("DPRAM", "REGS"):
            base = hex_literal(bases.get(f"USBCTRL_{region}_BASE", ""))
            if base is None:
                raise ValueError(f"missing USBCTRL_{region}_BASE in {addressmap}")
            source = source.replace(f"crate::sysctrl::USB_{region},", f"{base:#x},")
    for match in SLAVE_RE.finditer(source):
        name, base, size, aliases = match.groups()
        if name in slaves:
            raise ValueError(f"duplicate slave {name} in {path}")
        size = 0x4000 if size.strip() == "SLAVE_SLOT_SIZE" else rust_int(size)
        slaves[name] = (rust_int(base), size, aliases == "true")
    if not slaves:
        raise ValueError(f"no peripheral slaves parsed from {path}")
    return slaves


def hex_literal(rhs):
    rhs = rhs.split("//", 1)[0].strip()
    match = WRAPPED_HEX_RE.fullmatch(rhs)
    if match:
        return int(match.group(1), 16)
    if BARE_HEX_RE.fullmatch(rhs):
        return int(rhs, 16)
    return None


def parse_rp_header(path):
    definitions = {}
    for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        match = DEFINE_RE.match(line)
        if not match:
            continue
        name, rhs = match.groups()
        if name in definitions:
            raise ValueError(f"duplicate macro {name} at {path}:{lineno}")
        definitions[name] = (rhs, lineno)

    pairs = []
    for offset_name, (offset_rhs, lineno) in sorted(
        definitions.items(), key=lambda item: item[1][1]
    ):
        if not offset_name.endswith("_OFFSET"):
            continue
        stem = offset_name[: -len("_OFFSET")]
        reset_entry = definitions.get(stem + "_RESET")
        if reset_entry is None:
            continue
        offset = hex_literal(offset_rhs)
        reset = hex_literal(reset_entry[0])
        if offset is None or reset is None:
            continue
        if not (0 <= offset <= 0xFFFFFFFF and 0 <= reset <= 0xFFFFFFFF):
            raise ValueError(f"out-of-range register pair at {path}:{lineno}")
        pairs.append((stem, offset, reset))
    return pairs


def insert_reset(values, address, reset, source):
    if reset == 0:
        return
    previous = values.get(address)
    if previous is not None:
        if previous != reset:
            raise ValueError(
                f"conflicting resets at {address:#010x}: "
                f"{previous:#010x} versus {reset:#010x} ({source})"
            )
        return
    values[address] = reset


def generate_rp(repo, pico_sdk, soc):
    silicon_map = repo / "soc" / soc / "src" / "silicon_map.rs"
    addressmap = pico_sdk / "src" / soc / "hardware_regs/include/hardware/regs/addressmap.h"
    slaves = parse_slaves(silicon_map, addressmap)
    mapping = RP_HEADERS[soc]
    mapped_names = {name for names in mapping.values() for name in names}
    expected_names = mapped_names | RP_WITHOUT_REGISTER_HEADERS[soc]
    if set(slaves) != expected_names:
        missing = sorted(set(slaves) - expected_names)
        stale = sorted(expected_names - set(slaves))
        raise ValueError(f"{soc} slave mapping mismatch: unmapped={missing}, stale={stale}")

    regs_dir = (
        pico_sdk
        / "src"
        / soc
        / "hardware_regs"
        / "include"
        / "hardware"
        / "regs"
    )
    parsed_headers = {}
    for header in mapping:
        path = regs_dir / header
        if not path.is_file():
            raise FileNotFoundError(path)
        parsed_headers[header] = parse_rp_header(path)

    values = {}
    for header, names in mapping.items():
        pairs = parsed_headers[header]
        for name in names:
            base, size, aliases = slaves[name]
            seen_offsets = {}
            for stem, offset, reset in pairs:
                previous = seen_offsets.get(offset)
                if previous is not None and previous != reset:
                    raise ValueError(
                        f"conflicting {soc}/{name} offsets {offset:#x}: {stem} in {header}"
                    )
                seen_offsets[offset] = reset
                address = base + offset
                if not base <= address < base + size:
                    raise ValueError(f"{stem} escapes {soc}/{name}: {address:#010x}")
                if aliases and offset >= 0x1000:
                    raise ValueError(f"alias-shaped register offset {stem} in {soc}/{name}")
                if offset & 3:
                    raise ValueError(f"unaligned register offset {stem} in {soc}/{name}")
                insert_reset(values, address, reset, f"{header}:{stem}")
    return values


def xml_int(text):
    if isinstance(text, int):
        return text
    text = text.strip()
    if text.lower().startswith("0x"):
        return int(text, 16)
    if text.lower().startswith("0b"):
        return int(text, 2)
    return int(text, 10)


def direct_text(node, tag):
    child = node.find(tag)
    return None if child is None or child.text is None else child.text.strip()


def stm32_source_dir(repo, soc):
    if soc in ("stm32f411", "stm32f446"):
        return repo / "soc" / "stm32f4" / "src" / soc[5:]
    return repo / "soc" / soc / "src"


def generate_stm32(repo, cmsis_root, soc="stm32f411"):
    family = soc[:7]
    crate = "stm32h743" if soc == "stm32h753" else soc
    map_path = stm32_source_dir(repo, crate) / ("memory_map.rs" if soc == "stm32g071" else "silicon_map.rs")
    map_text = map_path.read_text(encoding="utf-8")
    if soc != "stm32g071":
        table = "H753_BASES" if soc == "stm32h753" else "PERIPHERAL_BASES"
        table_text = map_text.split(f"pub const {table}", 1)[1].split("];", 1)[0]
        allowed_names = set(re.findall(r"\(\s*[^,]+,\s*\"([^\"]+)\"\s*\)", table_text))
    else:
        table_text = map_text.split("pub const UNIMPLEMENTED", 1)[1].split("];", 1)[0]
        allowed_names = set(re.findall(r"\(\s*\"([^\"]+)\"\s*,", table_text))
    literal_bases = {
        name: rust_int(base)
        for base, name in re.findall(
            r"\(\s*(0x[0-9a-fA-F_]+),\s*\"([^\"]+)\"\s*\)", table_text
        )
    }

    source = cmsis_root / family / f"{soc.upper()}.svd"
    root = ET.parse(source).getroot()
    peripherals = {}
    for peripheral in root.findall("./peripherals/peripheral"):
        name = direct_text(peripheral, "name")
        if name in peripherals:
            raise ValueError(f"duplicate SVD peripheral {name}")
        peripherals[name] = peripheral

    def inherited_registers(peripheral, seen=()):
        name = direct_text(peripheral, "name")
        if name in seen:
            raise ValueError(f"derivedFrom cycle at {name}")
        registers = peripheral.find("registers")
        if registers is not None:
            return registers
        derived = peripheral.get("derivedFrom")
        if derived is None:
            raise ValueError(f"{name} has no registers or derivedFrom")
        source = peripherals.get(derived)
        if source is None:
            raise ValueError(f"{name} derives from missing peripheral {derived}")
        return inherited_registers(source, (*seen, name))

    device_reset = xml_int(direct_text(root, "resetValue") or "0")
    values = {}

    def walk_registers(registers, base, inherited_reset):
        for node in registers:
            if node.find("dim") is not None:
                raise ValueError(f"dim arrays are not supported in {source}")
            if node.tag == "cluster":
                if node.get("derivedFrom") is not None:
                    raise ValueError(f"derived clusters are not supported in {source}")
                offset = xml_int(direct_text(node, "addressOffset"))
                reset = xml_int(direct_text(node, "resetValue") or inherited_reset)
                walk_registers(node, base + offset, reset)
                continue
            if node.tag != "register":
                continue
            if node.get("derivedFrom") is not None:
                raise ValueError(f"derived registers are not supported in {source}")
            address = base + xml_int(direct_text(node, "addressOffset"))
            reset = xml_int(direct_text(node, "resetValue") or inherited_reset)
            insert_reset(values, address, reset, f"{source}:{direct_text(node, 'name')}")

    for name, peripheral in peripherals.items():
        if soc == "stm32h743" and (
            name in ("AXI", "DAC") or name.startswith(("SPI", "I2C", "ADC", "RAMECC"))
        ):
            continue
        if name not in allowed_names:
            continue
        base = xml_int(direct_text(peripheral, "baseAddress"))
        if name in literal_bases and literal_bases[name] != base:
            raise ValueError(
                f"SVD/base map mismatch for {name}: {base:#x} != {literal_bases[name]:#x}"
            )
        reset = xml_int(direct_text(peripheral, "resetValue") or device_reset)
        walk_registers(inherited_registers(peripheral), base, reset)

    if soc == "stm32h743":
        # The part-specific policy keeps these addresses unreachable on H743.
        values.update(generate_stm32(repo, cmsis_root, "stm32h753"))

    # RM0351 GPIO: only PA13 defaults to very high speed.
    if soc == "stm32l476":
        # SPI and I2C have live register models, including SPI CR2 reset.
        for addr in list(values):
            if addr & ~0x3FF in (0x40003800, 0x40003C00, 0x40005400, 0x40005800, 0x40005C00, 0x40013000):
                del values[addr]
        if values.get(0x48000008, 0) or values.pop(0x48000408, None) != 0xC0:
            raise ValueError("unexpected STM32L476 OSPEEDR reset; review override")
        values[0x48000008] = 0x0C000000

    # RM0383 and RM0390 §31.15.5 give AHBIDL=1; the SVD sets bit 29 instead.
    if soc in ("stm32f411", "stm32f446"):
        bases = [0x50000000] if soc == "stm32f411" else [0x50000000, 0x40040000]
        for base in bases:
            if values.get(base + 0x10) != 0x20000000:
                raise ValueError(f"unexpected {soc} GRSTCTL reset at {base:#x}; review override")
            values[base + 0x10] = 0x80000000
    return values


def fmt_u32(value):
    digits = f"{value:08x}"
    return f"0x{digits[:4]}_{digits[4:]}"


def render(source, commit, values, note=None):
    lines = [
        "// @generated by scripts/gen_lenient_reset_values.py; do not edit.",
        f"// Source: {source}",
        f"// Source submodule commit: {commit}",
    ]
    if note:
        lines.append(f"// {note}")
    lines.extend(["", "pub const RESET_VALUES: &[(u32, u32)] = &["])
    for address, reset in sorted(values.items()):
        lines.append(f"    ({fmt_u32(address)}, {fmt_u32(reset)}),")
    lines.extend(["];", ""])
    return "\n".join(lines)


def write_generated(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")


def generate_stm32_file(repo, cmsis_root, soc, stdout):
    values = generate_stm32(repo, cmsis_root, soc)
    note = None
    if soc == "stm32f411":
        note = "OTG_FS_GLOBAL.FS_GRSTCTL follows RM0383 (the SVD reset is 0x20000000)."
    elif soc == "stm32f446":
        note = "OTG FS and HS GRSTCTL follow RM0390 §31.15.5 (the SVD reset is 0x20000000)."
    elif soc == "stm32l476":
        note = "GPIOA and GPIOB OSPEEDR follow RM0351 GPIO."
    elif soc == "stm32h743":
        note = "STM32H753.svd adds CRYP and HASH, reachable only on H753."
    generated = render(
        f"third_party/cmsis-svd-stm32/{soc[:7]}/{soc.upper()}.svd",
        CMSIS_SVD_STM32_COMMIT, values, note,
    )
    if stdout:
        sys.stdout.write(generated)
    else:
        write_generated(stm32_source_dir(repo, soc) / "lenient_reset_values.rs", generated)
        print(f"{soc}: {len(values)} nonzero reset values")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo-root", type=Path, default=Path("."))
    parser.add_argument("--pico-sdk", type=Path, required=True)
    parser.add_argument("--cmsis-svd-stm32", type=Path, required=True)
    parser.add_argument("--target", choices=["stm32f103", "stm32g071", "stm32f411", "stm32f446", "stm32l476", "stm32h743"])
    parser.add_argument("--stdout", action="store_true")
    args = parser.parse_args()
    repo = args.repo_root.resolve()

    if args.target:
        generate_stm32_file(repo, args.cmsis_svd_stm32, args.target, args.stdout)
        return

    for soc in ("rp2040", "rp2350"):
        values = generate_rp(repo, args.pico_sdk, soc)
        source = (
            f"third_party/pico-sdk/src/{soc}/hardware_regs/include/hardware/regs/*.h"
        )
        text = render(source, PICO_SDK_COMMIT, values)
        write_generated(repo / "soc" / soc / "src" / "lenient_reset_values.rs", text)
        print(f"{soc}: {len(values)} nonzero reset values")

    for soc in ("stm32f103", "stm32f411", "stm32f446", "stm32g071", "stm32l476", "stm32h743"):
        generate_stm32_file(repo, args.cmsis_svd_stm32, soc, False)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, ET.ParseError) as error:
        print(f"error: {error}", file=sys.stderr)
        sys.exit(1)
