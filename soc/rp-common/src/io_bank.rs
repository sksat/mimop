//! IO_BANK0 and IO_QSPI shared by RP-family SoCs.
//!
//! Parameterized over the MMIO base and pin count: RP2040 has 30 pins at
//! 0x40014000, RP2350 has 48 pins at 0x40028000. Register layout
//! (GPIOx_STATUS / GPIOx_CTRL pairs, 8 bytes per pin) is identical.

mod qspi;
pub use qspi::{QspiIo, QspiSource};
use std::collections::BTreeMap;

/// FUNCSEL values used by the emulator:
/// - 5 = SIO (default after reset)
/// - 6 = PIO0
/// - 7 = PIO1
/// - 8 = PIO2 (RP2350 only)
///
/// These constants are SoC-agnostic; an RP2040 IO_BANK0 will simply never
/// see FUNCSEL=8 in practice because RP2040 has no PIO2.
/// Source: RP2350 datasheet §9.5 (GPIO function table), RP2040 datasheet §2.19.
pub const FUNCSEL_SIO: u8 = 5;
pub const FUNCSEL_PWM: u8 = 4;
pub const FUNCSEL_PIO0: u8 = 6;
pub const FUNCSEL_PIO1: u8 = 7;
pub const FUNCSEL_PIO2: u8 = 8;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IoBank0 {
    /// MMIO base address of the 4KB register block.
    base: u32,
    /// FUNCSEL per pin. Default is 0x1F (NULL function at reset).
    funcsel: Vec<u8>,
    /// Pin bits grouped by FUNCSEL value.
    // Cache: rebuilt from restored per-pin FUNCSEL values.
    #[serde(skip)]
    func_mask: [u64; 32],
    #[serde(skip)]
    overrides: [Override; 4],
    #[serde(skip)]
    active: u64,
    #[serde(skip)]
    serial_outputs: bool,
    uart_wire: Option<[u8; 8]>,
    irq: GpioIrq,
    pub pads: crate::pads::PadBank,
    /// Generic readback for non-FUNCSEL registers.
    registers: BTreeMap<u32, u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Override {
    force: u64,
    xor: u64,
}

impl Override {
    #[inline]
    fn apply(self, pins: u64) -> u64 {
        (pins & !self.force) ^ self.xor
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct GpioIrq {
    previous: u64,
    edges: [u32; 6],
    // INTE and INTF for PROC0, PROC1 and DORMANT_WAKE.
    config: [[u32; 6]; 6],
}

impl IoBank0 {
    // RP2040 §2.19.6.1, RP2350 §9.11.1. Each row has eight GPIOs per word.
    fn irq_register(&self, offset: u32) -> Option<(usize, usize)> {
        let (base, width) = match self.pin_count() {
            6 => (0x30, 1),
            8 => (0x218, 1),
            30 => (0xf0, 4),
            _ => (0x230, 6),
        };
        let word = offset.checked_sub(base)? as usize / 4;
        (word < 10 * width).then_some((word / width, word % width))
    }

    /// Bit 63 shares the existing window guard with the override mask.
    pub fn needs_precise_gpio(&self) -> bool {
        self.active != 0
            || self
                .pads
                .needs_precise_drive(!self.func_mask(31) & ((1u64 << 48) - 1))
    }
    pub fn irq_enabled(&self) -> bool {
        self.active >> 63 != 0
    }
    fn refresh_irq_guard(&mut self) {
        self.active &= !(1 << 63);
        if self.irq.config.iter().flatten().any(|&v| v != 0) {
            self.active |= 1 << 63;
        }
    }

    /// TX, RX, CTS, RTS for UART0 followed by the same four signals for UART1.
    pub fn wire_uart(&mut self, pins: [u8; 8]) -> Result<(), String> {
        if pins.iter().enumerate().any(|(i, &p)| {
            usize::from(p) >= self.funcsel.len()
                || pins[..i].contains(&p)
                || self.uart_mask(i) & (1 << p) == 0
        }) {
            return Err("invalid UART wiring".into());
        }
        self.uart_wire = Some(pins);
        Ok(())
    }
    fn uart_mask(&self, i: usize) -> u64 {
        let mask = [0x1001_1001_1001, 0x0110_0110_0110][i / 4] << (i % 4);
        if i % 4 < 2 && self.pin_count() == 48 {
            mask | mask << 2
        } else {
            mask
        }
    }
    /// The pads that carry a UART signal: TXD, RXD, CTS and RTS of UART0, then of UART1.
    fn uart_pins(&self, signal: usize) -> u64 {
        let pins = self.uart_mask(signal);
        let mut selected = pins & self.func_mask(2);
        if self.pin_count() == 48 && signal % 4 < 2 {
            // RP2350 offers TXD and RXD on the CTS and RTS pads too, as function 11.
            let own = 0x3333_3333_3333;
            selected = (pins & own & self.func_mask(2)) | (pins & !own & self.func_mask(11));
        }
        selected
    }
    pub fn txd_pins(&self, uart: usize) -> u64 {
        self.uart_pins(4 * uart)
    }
    pub fn rxd_pins(&self, uart: usize) -> u64 {
        self.uart_pins(4 * uart + 1)
    }
    /// What the transmitters drive onto their pads, as levels and output enables.
    pub fn txd_outputs(&self, now: u64, ports: [&crate::pl011::Uart; 2]) -> (u64, u64) {
        let (mut out, mut oe) = (0, 0);
        for (i, uart) in ports.into_iter().enumerate() {
            let pins = self.uart_pins(4 * i);
            oe |= pins;
            if pins != 0 && uart.tx_pad(now) {
                out |= pins;
            }
        }
        if oe == 0 {
            return (0, 0);
        }
        let pins = oe;
        let (out, oe) = self.drive(out, oe);
        let (out, oe) = self.pads.drive(out & pins, oe & pins);
        (out & pins, oe & pins)
    }
    /// What the chip applies to a pad. `out` and `oe` are the resolved outputs without TXD,
    /// whose bits are computed only for an observer.
    pub fn pad_drive(
        &self,
        pin: u8,
        out: u64,
        oe: u64,
        now: u64,
        uarts: [&crate::pl011::Uart; 2],
    ) -> mimop::board_io::PadDrive {
        let (txd, txd_oe) = self.txd_outputs(now, uarts);
        let bit = 1 << pin;
        if (oe | txd_oe) & bit != 0 {
            mimop::board_io::PadDrive::output((out & oe | txd) & bit != 0)
        } else {
            self.pads.pull(pin)
        }
    }
    fn refresh_serial_outputs(&mut self) {
        self.serial_outputs =
            self.func_mask(if self.pin_count() == 30 { 9 } else { 10 }) & 0x9249_2492_4924 != 0
                || self.func_mask(1) != 0
                || self.func_mask(2) & 0x8888_8888_8888 != 0;
    }
    #[inline]
    pub fn has_serial_outputs(&self) -> bool {
        self.serial_outputs
    }

    #[inline]
    pub fn modem_active(&self) -> bool {
        self.uart_wire.is_some() || self.func_mask(2) & 0xcccc_cccc_cccc != 0
    }
    #[inline]
    pub fn rts_outputs(&self, a: &crate::pl011::Uart, b: &crate::pl011::Uart) -> (u64, u64) {
        let pins = self.func_mask(2) & 0x8888_8888_8888;
        if pins == 0 {
            return (0, 0);
        }
        let mut out = 0;
        if a.n_rts() {
            out |= self.uart_mask(3)
        }
        if b.n_rts() {
            out |= self.uart_mask(7)
        }
        (out & pins, pins)
    }
    pub fn wire_boundary(
        &self,
        now: u64,
        pads: u64,
        a: &mut crate::pl011::Uart,
        b: &mut crate::pl011::Uart,
    ) {
        if let Some(w) = self.uart_wire {
            self.deliver(now, &w, 0, a, b);
            self.deliver(now, &w, 4, b, a);
        }
        self.sample_uart_inputs(now, pads, a, b);
    }
    /// Bring the pad levels to the receivers: RXD where something outside drives it, and CTS.
    pub fn sample_uart_inputs(
        &self,
        now: u64,
        mut pads: u64,
        a: &mut crate::pl011::Uart,
        b: &mut crate::pl011::Uart,
    ) {
        if let Some(w) = self.uart_wire {
            let (out, oe) = self.rts_outputs(a, b);
            let (out, oe) = self.drive(out, oe);
            let (out, oe) = self.pads.drive(out, oe);
            for (from, to) in [(w[3], w[6]), (w[7], w[2])] {
                if oe & (1 << from) != 0 {
                    pads = (pads & !(1 << to)) | (((out >> from) & 1) << to);
                }
            }
        }
        for (i, uart) in [&mut *a, &mut *b].into_iter().enumerate() {
            let pins = self.uart_pins(4 * i + 1);
            if pins != 0 && (pins & self.pads.mask != 0 || uart.has_rx_line()) {
                uart.set_rx_line(self.inputs(pads) & pins != 0, now);
            }
        }
        let inputs = self.inputs(pads) & self.func_mask(2);
        a.set_n_cts(inputs & self.uart_mask(2) != 0);
        b.set_n_cts(inputs & self.uart_mask(6) != 0);
    }
    fn deliver(
        &self,
        now: u64,
        w: &[u8; 8],
        i: usize,
        src: &crate::pl011::Uart,
        dst: &mut crate::pl011::Uart,
    ) {
        let Some(byte) = src.finishing(now) else {
            return;
        };
        let tx = 1u64 << w[i];
        let rx = 1u64 << w[(i ^ 4) + 1];
        let selected = (self.func_mask(2) & 0x3333_3333_3333)
            | if self.pin_count() == 48 {
                self.func_mask(11) & 0xcccc_cccc_cccc
            } else {
                0
            };
        if selected & tx == 0 || selected & rx == 0 {
            return;
        }
        let level = |bit: bool| {
            let (out, oe) = self.drive(if bit { tx } else { 0 }, tx);
            let (out, oe) = self.pads.drive(out, oe);
            oe & tx != 0 && self.inputs(if out & tx != 0 { rx } else { 0 }) & rx != 0
        };
        if !level(false) && level(true) {
            dst.receive_wire(byte, now);
        }
    }
    /// TXD is scheduled by frame. Sample its bits only when GPIO IRQs
    /// observe the pads (FUNCSEL values from hardware/regs/io_bank0.h).
    pub fn sample_with_uart(
        &mut self,
        mut pads: u64,
        external: u64,
        now: u64,
        ports: [&crate::pl011::Uart; 2],
    ) {
        let alt = if self.pin_count() == 48 {
            self.func_mask(11) >> 2
        } else {
            0
        };
        for (uart, mask) in ports.into_iter().zip([0x1001_1001_1001, 0x0110_0110_0110]) {
            let selected = (mask & self.func_mask(2)) | ((mask & alt) << 2);
            if selected != 0 {
                let (out, oe) = self.drive(if uart.tx_pad(now) { selected } else { 0 }, selected);
                let (out, oe) = self.pads.drive(out, oe);
                pads = (pads & !selected) | (((out & oe) | (external & !oe)) & selected);
            }
        }
        self.sample_irq(pads);
    }

    /// Capture pad transitions after IRQOVER, independently of INOVER.
    pub fn sample_irq(&mut self, pads: u64) {
        let pins = self.overrides[3].apply(pads & self.pads.ie);
        let mut changed = (pins ^ self.irq.previous) & 0xffff_ffff_ffff;
        self.irq.previous = pins;
        while changed != 0 {
            let pin = changed.trailing_zeros() as usize;
            let edge = if pins & (1 << pin) != 0 { 8 } else { 4 };
            self.irq.edges[pin / 8] |= edge << (4 * (pin % 8));
            changed &= changed - 1;
        }
    }
    fn valid_bits(&self, word: usize) -> u32 {
        if matches!((self.pin_count(), word), (30, 3) | (6, 0)) {
            0xffffff
        } else {
            u32::MAX
        }
    }
    fn raw(&self, word: usize, pins: u64) -> u32 {
        let mut bits = self.irq.edges[word];
        for i in 0..8 {
            bits |= (1 + ((pins >> (word * 8 + i)) & 1) as u32) << (4 * i);
        }
        bits & self.valid_bits(word)
    }
    fn masked(&self, target: usize, word: usize, pins: u64) -> u32 {
        let enable = self.irq.config[2 * target][word];
        let force = self.irq.config[2 * target + 1][word];
        if enable == 0 {
            force
        } else {
            force | (enable & self.raw(word, pins))
        }
    }
    fn irq_read(&self, row: usize, word: usize, pins: u64) -> u32 {
        match row {
            0 => self.raw(word, pins),
            3 | 6 | 9 => self.masked(row / 3 - 1, word, pins),
            _ => self.irq.config[row - 1 - row / 3][word],
        }
    }
    pub fn pending_pins(&self, target: usize) -> u64 {
        let mut result = 0;
        for word in 0..6 {
            let mut status = self.masked(target, word, self.irq.previous);
            while status != 0 {
                let shift = status.trailing_zeros() & !3;
                result |= 1u64 << (word * 8 + shift as usize / 4);
                status &= !(15 << shift);
            }
        }
        result
    }
    /// RP2350 §9.11.1 IRQSUMMARY, split by ACCESSCTRL.GPIO_NSMASK.
    pub fn summary(&self, offset: u32, ns: u64) -> u32 {
        if self.pin_count() == 8 {
            let pins = self.pending_pins(((offset - 0x200) / 8) as usize);
            return (pins & if offset & 4 == 0 { !ns } else { ns }) as u32;
        }
        let pins = self.pending_pins(((offset - 0x200) / 16) as usize);
        let mask = if offset & 8 == 0 { !ns } else { ns };
        ((pins & mask) >> ((offset & 4) * 8)) as u32
    }

    // GPIOx_CTRL fields in OUTOVER, OEOVER, INOVER, IRQOVER order (RP2040 §2.19.6.1, RP2350 §9.11).
    fn update_overrides(&mut self, pin: usize, value: u32) {
        let bit = 1u64 << pin;
        let shifts = if matches!(self.pin_count(), 30 | 6) {
            [8, 12, 16, 28]
        } else {
            [12, 14, 16, 28]
        };
        self.active &= !bit;
        for (mask, shift) in self.overrides.iter_mut().zip(shifts) {
            let mode = (value >> shift) & 3;
            mask.force = (mask.force & !bit) | if mode >= 2 { bit } else { 0 };
            mask.xor = (mask.xor & !bit) | if mode & 1 != 0 { bit } else { 0 };
            if mode != 0 {
                self.active |= bit;
            }
        }
    }
    #[inline]
    pub fn has_overrides(&self) -> bool {
        self.active << 1 != 0
    }
    #[inline]
    pub fn drive(&self, out: u64, oe: u64) -> (u64, u64) {
        (self.overrides[0].apply(out), self.overrides[1].apply(oe))
    }
    #[inline]
    pub fn inputs(&self, pads: u64) -> u64 {
        self.overrides[2].apply(pads & self.pads.ie)
    }
    /// The byte-level I2C network joins wired controllers when their
    /// released SDA and SCL pins can sample high and drive low.
    pub fn i2c_pins(&self, levels: u64) -> u64 {
        self.func_mask(3) & self.inputs(levels) & !(self.pads.od | self.pads.iso)
    }
    fn pad_input(&self, out: u64, oe: u64, input: u64) -> u64 {
        let (out, oe) = self.pads.drive(out, oe);
        ((out & oe) | (input & !oe)) & self.pads.ie
    }
    pub fn status(&self, pin: u32, out: u64, oe: u64, input: u64) -> u32 {
        let (drive, enable) = self.drive(out, oe);
        let pads = self.pad_input(drive, enable, input);
        let bit = |x: u64| ((x >> pin) & 1) as u32;
        let mut value = bit(drive) << 9
            | bit(enable) << 13
            | bit(pads) << 17
            | bit(self.overrides[3].apply(pads)) << 26;
        if matches!(self.pin_count(), 30 | 6) {
            value |= bit(out) << 8 | bit(oe) << 12 | bit(self.inputs(pads)) << 19 | bit(pads) << 24;
        }
        value
    }
    pub fn read_with_status(&self, address: u32, source: impl FnOnce() -> (u64, u64, u64)) -> u32 {
        let offset = address - self.base;
        if offset < self.pin_count() as u32 * 8 && offset.is_multiple_of(8) {
            let (out, oe, input) = source();
            self.status(offset / 8, out, oe, input)
        } else if !self.irq_enabled()
            && let Some((0, word)) = self.irq_register(offset)
        {
            let (out, oe, input) = source();
            let (out, oe) = self.drive(out, oe);
            self.raw(
                word,
                self.overrides[3].apply(self.pad_input(out, oe, input)),
            )
        } else {
            self.read(address)
        }
    }

    /// Rebuild the lookup masks after restoring the architectural pin selectors.
    pub fn restore_caches(&mut self) -> bool {
        if self.funcsel.iter().any(|&f| f > 31) || self.funcsel.len() > 64 {
            return false;
        }
        self.refresh_irq_guard();
        self.func_mask = [0; 32];
        for (pin, &func) in self.funcsel.iter().enumerate() {
            self.func_mask[func as usize] |= 1u64 << pin;
        }
        self.refresh_serial_outputs();
        for pin in 0..self.pin_count() {
            self.update_overrides(pin, self.read(self.base + 4 + 8 * pin as u32));
        }
        true
    }

    /// MMIO base selected by the mounted SoC.
    pub fn base(&self) -> u32 {
        self.base
    }

    /// The configured pin count is fixed by the mounted SoC.
    pub fn pin_count(&self) -> usize {
        self.funcsel.len()
    }

    /// Create the bank for `pin_count` pins at MMIO `base`.
    pub fn new(base: u32, pin_count: usize) -> Self {
        // Reset value: FUNCSEL = 0x1F (null) for all pins.
        // Pre-populate GPIOx_CTRL registers so read-modify-write sees correct reset state.
        let mut registers = BTreeMap::new();
        for pin in 0..pin_count as u32 {
            let ctrl_offset = 0x004 + pin * 8;
            registers.insert(ctrl_offset, 0x1F);
        }
        Self {
            base,
            funcsel: vec![0x1F; pin_count],
            func_mask: {
                let mut masks = [0; 32];
                masks[0x1F] = if pin_count >= 64 {
                    u64::MAX
                } else {
                    (1u64 << pin_count) - 1
                };
                masks
            },
            overrides: Default::default(),
            active: 0,
            serial_outputs: false,
            uart_wire: None,
            irq: Default::default(),
            pads: crate::pads::PadBank::rp2040(),
            registers,
        }
    }

    #[inline]
    pub fn contains(&self, address: u32) -> bool {
        (self.base..self.base + 0x1000).contains(&address)
    }

    #[inline]
    pub fn read(&self, address: u32) -> u32 {
        let offset = address - self.base;
        if let Some((row, word)) = self.irq_register(offset) {
            return self.irq_read(row, word, self.irq.previous);
        }
        if self.pin_count() == 48 && (0x200..0x230).contains(&offset) {
            return self.summary(offset, 0);
        }
        // GPIOx_STATUS registers: return 0 (read-only hardware status)
        if offset < (self.funcsel.len() as u32) * 8 && offset.is_multiple_of(8) {
            return 0;
        }
        // All other registers (including GPIOx_CTRL) stored in map
        self.registers.get(&offset).copied().unwrap_or(0)
    }

    pub fn write(&mut self, address: u32, value: u32) {
        let offset = address - self.base;
        if let Some((row, word)) = self.irq_register(offset) {
            match row {
                0 => self.irq.edges[word] &= !value,
                3 | 6 | 9 => (),
                _ => {
                    self.irq.config[row - 1 - row / 3][word] = value & self.valid_bits(word);
                    self.refresh_irq_guard();
                }
            }
            return;
        }
        if self.pin_count() == 48 && (0x200..0x230).contains(&offset) {
            return; // IRQSUMMARY is read-only.
        }
        // GPIOx_CTRL registers: store full value, also extract FUNCSEL (bits[4:0])
        let ctrl_end = 0x004 + (self.funcsel.len() as u32) * 8;
        if (0x004..ctrl_end).contains(&offset) && (offset - 0x004).is_multiple_of(8) {
            let pin = ((offset - 0x004) / 8) as usize;
            self.update_overrides(pin, value);
            let new_funcsel = (value & 0x1F) as u8;
            let old_funcsel = self.funcsel[pin];
            if old_funcsel != new_funcsel {
                if pin < 64 {
                    let bit = 1u64 << pin;
                    self.func_mask[old_funcsel as usize] &= !bit;
                    self.func_mask[new_funcsel as usize] |= bit;
                }
                self.funcsel[pin] = new_funcsel;
                self.refresh_serial_outputs();
            }
        }
        self.registers.insert(offset, value);
    }

    /// Get FUNCSEL for a specific pin.
    #[inline]
    pub fn funcsel(&self, pin: usize) -> u8 {
        if pin < self.funcsel.len() {
            self.funcsel[pin]
        } else {
            0x1F
        }
    }

    #[inline]
    pub fn func_mask(&self, funcsel: u8) -> u64 {
        self.func_mask[(funcsel & 0x1F) as usize]
    }
}

impl mimop::state::RestoreState for IoBank0 {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self
            .uart_wire
            .is_none_or(|w| w.iter().all(|&p| usize::from(p) < self.funcsel.len()))
            && self.funcsel.len() <= 64
            && self.funcsel.iter().all(|&f| f <= 31)
        {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "IoBank0 state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
#[cfg(test)]
mod tests {
    use super::IoBank0;

    #[test]
    fn func_masks_track_register_writes() {
        for pin_count in [30usize, 48] {
            let base = 0x4001_4000;
            let mut bank = IoBank0::new(base, pin_count);
            let check = |bank: &IoBank0| {
                for funcsel in 0..32u8 {
                    let expected = (0..pin_count).fold(0u64, |mask, pin| {
                        mask | (u64::from(bank.funcsel(pin) == funcsel) << pin)
                    });
                    assert_eq!(bank.func_mask(funcsel), expected);
                    assert_eq!(bank.func_mask(funcsel | 0xE0), expected);
                }
            };
            check(&bank);
            for step in 0..256u32 {
                let pin = (step as usize * 17) % pin_count;
                let ctrl = base + 4 + pin as u32 * 8;
                let value = (step.wrapping_mul(13) ^ (step >> 2)) & 0x1F;
                bank.write(ctrl, 0xAB00 | value);
                bank.write(ctrl, 0xCD00 | value); // same FUNCSEL, different upper bits
                bank.write(ctrl - 4, step); // STATUS
                bank.write(base + 0x300 + step * 4, step); // other register
                check(&bank);
            }
        }
    }
}

#[cfg(test)]
mod override_tests {
    use super::*;
    use proptest::prelude::*;
    proptest! {
    #[test]
    fn overrides_match_independent_pins(ctrl in prop::collection::vec(any::<u32>(),48), out:u64, oe:u64, input:u64) {
        check_pins(&ctrl,out,oe,input);
    }
    }
    fn check_pins(ctrl: &[u32], out: u64, oe: u64, input: u64) {
        for count in [30, 48] {
            let mut bank = IoBank0::new(0, count);
            for (pin, &value) in ctrl.iter().take(count).enumerate() {
                bank.write(pin as u32 * 8 + 4, !value);
                bank.write(pin as u32 * 8 + 4, value);
            }
            for _ in 0..2 {
                let (o, e) = bank.drive(out, oe);
                let pads = (o & e) | (input & !e);
                for (pin, &v) in ctrl.iter().take(count).enumerate() {
                    let bit = |x: u64| ((x >> pin) & 1) as u32;
                    let apply = |x: u32, s: u32| match (v >> s) & 3 {
                        0 => x,
                        1 => x ^ 1,
                        2 => 0,
                        _ => 1,
                    };
                    let a = apply(bit(out), if count == 30 { 8 } else { 12 });
                    let b = apply(bit(oe), if count == 30 { 12 } else { 14 });
                    let p = if b == 1 { a } else { bit(input) };
                    let i = apply(p, 16);
                    assert_eq!((bit(o), bit(e), bit(bank.inputs(pads))), (a, b, i));
                    let mut status = a << 9 | b << 13 | p << 17 | apply(p, 28) << 26;
                    if count == 30 {
                        status |= bit(out) << 8 | bit(oe) << 12 | i << 19 | p << 24;
                    }
                    assert_eq!(bank.status(pin as u32, out, oe, input), status);
                }
                assert!(bank.restore_caches());
            }
        }
    }
}

#[cfg(test)]
mod irq_tests {
    use super::*;
    // pico-sdk src/{rp2040,rp2350}/hardware_regs/include/hardware/regs/io_bank0.h
    // INTR0_GPIO0_{LEVEL_LOW,LEVEL_HIGH,EDGE_LOW,EDGE_HIGH} = bits 0..3.
    #[test]
    fn raw_levels_edges_and_ack() {
        let mut b = IoBank0::new(0, 30);
        assert_eq!(b.read(0xf0) & 15, 1);
        b.sample_irq(1);
        assert_eq!(b.read(0xf0) & 15, 10);
        b.sample_irq(0);
        assert_eq!(b.read(0xf0) & 15, 13);
        b.write(0xf0, 9);
        assert_eq!(b.read(0xf0) & 15, 5);
        b.write(0xf0, 4);
        b.write(4, 1 << 28);
        b.sample_irq(0);
        assert_eq!(b.read(0xf0) & 15, 10);
        b.write(0xf0, 8);
        b.sample_irq(0);
        assert_eq!(b.read(0xf0) & 15, 2);
        assert_eq!(b.read(0xfc), 0x111111);
    }
    #[test]
    fn targets_and_force() {
        let mut b = IoBank0::new(0, 30);
        b.write(0x100, 8);
        b.write(0x140, 2);
        b.write(0x160, 1);
        assert_eq!(b.read(0x180), 1);
        b.sample_irq(1);
        assert_eq!(b.read(0x120), 8);
        assert_eq!(b.read(0x150), 2);
        assert_eq!(b.read(0x180), 0);
        b.write(0x150, 0);
        assert_eq!(b.read(0x150), 2);
        for a in [0x100, 0x140, 0x160] {
            b.write(a, 0);
        }
        assert!(!b.irq_enabled());
    }
    #[test]
    fn gpio47_summary() {
        let mut b = IoBank0::new(0, 48);
        b.write(0x214, u32::MAX);
        assert!(!b.registers.contains_key(&0x214));
        b.write(0x2a4, 1 << 31);
        b.sample_irq(1 << 47);
        assert_eq!(b.read(0x244) >> 28, 10);
        assert_eq!(b.read(0x2d4), 1 << 31);
        assert_eq!(b.summary(0x214, 0), 1 << 15);
        assert_eq!(b.summary(0x21c, 0), 0);
        assert_eq!(b.summary(0x21c, 1 << 47), 1 << 15);
        assert_eq!(b.summary(0x214, 1 << 47), 0);
    }
}

#[cfg(test)]
mod qspi_tests {
    use super::*;
    // third_party/pico-sdk/src/{rp2040,rp2350}/hardware_regs/{RP*.svd,include/hardware/regs/io_qspi.h}
    #[test]
    fn qspi_registers() {
        for (count, intr, mask) in [(6, 0x30, 0xffffff), (8, 0x218, u32::MAX)] {
            let mut b = IoBank0::new(0, count);
            assert_eq!(b.read(4), 31);
            assert_eq!(b.read(intr), 0x11111111 & mask);
            for t in 0..3 {
                let e = intr + 4 + t * 12;
                assert_eq!((b.read(e), b.read(e + 4), b.read(e + 8)), (0, 0, 0));
                b.write(e, u32::MAX);
                assert_eq!(b.read(e), mask);
                b.write(e + 4, 8);
                b.sample_irq(2);
                assert_eq!(b.read(e + 8) & 255, 0xa9);
                b.write(intr, 0xff);
                assert_eq!(b.read(e + 8) & 255, 0x29);
                b.sample_irq(0);
                b.write(intr, 0xff);
                b.write(e, 0);
                b.write(e + 4, 0);
                assert!(!b.irq_enabled());
            }
        }
    }
}

// RP2040 §§2.19, 4.2.4 and RP2350 §9.4. AUX moves only the data pair.
#[test]
fn flow_control_uses_muxed_pads() {
    use crate::pl011::{RxEnqueue, Uart};
    for (count, w, func, shift) in [
        (30, [0, 1, 2, 3, 4, 5, 6, 7], 2, 8),
        (48, [34, 35, 2, 3, 38, 39, 6, 7], 11, 12),
    ] {
        let mut io = IoBank0::new(0, count);
        io.wire_uart(w).unwrap();
        for (i, &pin) in w.iter().enumerate() {
            io.write(4 + 8 * u32::from(pin), if i % 4 < 2 { func } else { 2 });
        }
        let (mut a, mut b) = (Uart::new().with_tx_wire_enabled(), Uart::new());
        for u in [&mut a, &mut b] {
            u.write(36, 1);
            u.write(44, 0x70);
            u.write(48, 0xc301);
            u.write(52, 0);
        }
        for i in 0..5 {
            a.write(0, i);
        }
        for _ in 0..5 {
            let now = a.next_wire_due();
            io.wire_boundary(now, 0, &mut a, &mut b);
            a.commit_due_tx(now);
        }
        assert_eq!(io.rts_outputs(&a, &b), (128, 136));
        assert_eq!(a.next_wire_due(), u64::MAX);
        assert!(matches!(
            b.enqueue_rx_paced(55, 10),
            RxEnqueue::QueueFull { .. }
        ));
        assert_eq!(b.read_dr(), 0);
        io.sample_uart_inputs(0, 0, &mut a, &mut b);
        assert_eq!(a.next_wire_due(), 0);
        b.write(48, 0x301);
        io.sample_uart_inputs(0, 0, &mut a, &mut b);
        assert_eq!(a.read(24) & 1, 0);
        io.write(4 + 7 * 8, 2 | (1 << shift));
        io.sample_uart_inputs(0, 0, &mut a, &mut b);
        assert_eq!(a.read(24) & 1, 1);
        io.write(4 + 2 * 8, 2 | (1 << 16));
        io.sample_uart_inputs(0, 0, &mut a, &mut b);
        assert_eq!(a.read(24) & 1, 0);
    }
}
