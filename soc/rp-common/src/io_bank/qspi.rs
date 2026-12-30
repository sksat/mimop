//! QSPI mux and pad wiring. Pin numbers follow INTR, including USB on RP2350.
use super::{FUNCSEL_SIO, IoBank0};
use crate::write_kind::WriteKind;

#[derive(Debug, Clone, Copy, Default)]
pub struct QspiSource {
    pub out: u32,
    pub oe: u32,
    pub bootsel: bool,
    pub cs_low: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QspiIo {
    pub bank: IoBank0,
    previous: u64,
}

impl QspiIo {
    pub fn new(count: usize, pads: &[u32; 7]) -> Self {
        let mut io = Self {
            bank: IoBank0::new(0, count),
            previous: 0,
        };
        for (i, &cfg) in pads.iter().enumerate().skip(1) {
            io.configure(i as u32 * 4, cfg, QspiSource::default());
        }
        io
    }
    pub fn reset_io(&mut self) {
        let mut bank = IoBank0::new(0, self.bank.pin_count());
        bank.pads = self.bank.pads.clone();
        self.bank = bank;
    }
    fn first(&self) -> u32 {
        self.bank.pin_count() as u32 - 6
    }
    fn source(&self, s: QspiSource) -> (u64, u64, u64) {
        let sio = self.bank.func_mask(FUNCSEL_SIO);
        let clk = 1 << self.first();
        let ss = clk << 1;
        let xip = self.bank.func_mask(0);
        // Between transfers SCLK is idle and data lanes are released. Only
        // transaction-level CS is observable. BOOTSEL grounds the SS net.
        let out = (s.out as u64 & sio) | if s.cs_low || s.bootsel { 0 } else { xip & ss };
        let oe = (s.oe as u64 & sio) | (xip & (clk | ss));
        let input = self.bank.pads.floating(self.previous) & if s.bootsel { !ss } else { u64::MAX };
        (out, oe, input)
    }
    fn levels(&self, s: QspiSource) -> u64 {
        let (out, oe, input) = self.source(s);
        let (out, oe) = self.bank.drive(out, oe);
        let (out, oe) = self.bank.pads.drive(out, oe);
        (out & oe) | (input & !oe)
    }
    pub fn inputs(&self, s: QspiSource) -> u32 {
        self.bank.inputs(self.levels(s)) as u32
    }
    pub fn settle(&mut self, s: QspiSource) {
        self.previous = self.levels(s);
        if self.bank.irq_enabled() {
            self.bank.sample_irq(self.previous);
        }
    }
    fn pad_pin(&self, off: u32) -> Option<u32> {
        // PADS_QSPI orders SS after SD3.
        Some(
            self.first()
                + match off {
                    4 => 0,
                    8 | 12 | 16 | 20 => off / 4,
                    24 => 1,
                    _ => return None,
                },
        )
    }
    pub fn configure(&mut self, off: u32, cfg: u32, s: QspiSource) {
        let Some(pin) = self.pad_pin(off) else { return };
        let (out, oe, _) = self.source(s);
        let (out, oe) = self.bank.drive(out, oe);
        self.bank.pads.configure(pin, cfg, out, oe, self.levels(s));
        self.settle(s);
    }
    pub fn read(&self, off: u32, s: QspiSource, ns: u32) -> u32 {
        if self.first() == 2 && (0x200..0x218).contains(&off) {
            return self.bank.summary(off, ns.into());
        }
        self.bank.read_with_status(off, || self.source(s))
    }
    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind, s: QspiSource) {
        let intr = self.bank.irq_register(off) == Some((0, 0));
        let value = if intr {
            if !self.bank.irq_enabled() {
                self.bank.sample_irq(self.levels(s));
            }
            val
        } else if off < 8 * self.bank.pin_count() as u32 && off & 7 == 4 {
            kind.apply(self.bank.read(off), val)
                & if self.first() == 0 {
                    0x3003331f
                } else {
                    0x3003f01f
                }
        } else if self.bank.irq_register(off).is_some() {
            kind.apply(self.bank.read(off), val)
        } else {
            return;
        };
        self.bank.write(off, value);
        self.settle(s);
    }
    fn observes_flash(&self, c: u32) -> bool {
        let (oe_shift, out_shift) = if self.first() == 0 { (12, 8) } else { (14, 12) };
        let oe = (c >> oe_shift) & 3;
        let out = (c >> out_shift) & 3;
        c & 31 == 0 && oe != 2 && !(oe == 3 && out >= 2) && c & (2 << 28) == 0
    }

    // Reconnecting a pad can expose a previously masked flash signal.
    pub fn pad_needs_flash(&self, off: u32, cfg: u32) -> bool {
        if !self.bank.irq_enabled() || cfg & 0x1c0 != 0x40 {
            return false;
        }
        let Some(pin) = self.pad_pin(off) else {
            return false;
        };
        let armed = [0, 2, 4]
            .into_iter()
            .any(|i| self.bank.irq.config[i][0] & (15 << (4 * pin)) != 0);
        armed && self.observes_flash(self.bank.read(pin * 8 + 4))
    }
    // Check the effective write so aliases, remuxing and independent
    // software forces do not spuriously require a flash waveform.
    pub fn needs_flash(&self, off: u32, val: u32, kind: WriteKind) -> bool {
        let first = self.first();
        let ctrl = off >= first * 8 && off < (first + 6) * 8 && off & 7 == 4;
        if !ctrl && !matches!(self.bank.irq_register(off), Some((1 | 4 | 7, 0))) {
            return false;
        }
        let after = |addr| {
            let old = self.bank.read(addr);
            if addr == off {
                kind.apply(old, val)
            } else {
                old
            }
        };
        let base = if first == 0 { 0x34 } else { 0x21c };
        let enabled = after(base) | after(base + 12) | after(base + 24);
        (first..first + 6).any(|pin| {
            if enabled & (15 << (pin * 4)) == 0 || (ctrl && pin != off / 8) {
                return false;
            }
            self.observes_flash(after(pin * 8 + 4))
                && self.bank.pads.ie & !(self.bank.pads.od | self.bank.pads.iso) & (1 << pin) != 0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WriteKind::{Clr, Normal, Set};

    // pico-sdk hardware/regs/{io_qspi,pads_qspi}.h and the SS pin layouts
    // in RP2040.svd and RP2350.svd.
    #[test]
    fn only_diagnose_connected_flash_events() {
        for (count, ctrl, inte, oe, fall) in [(6, 12, 0x34, 12, 0x40), (8, 28, 0x21c, 14, 0x4000)] {
            let mut q = QspiIo::new(count, &[0, 0x56, 0x52, 0x52, 0x52, 0x52, 0x5a]);
            let s = QspiSource::default();
            q.write(ctrl, 0, Normal, s);
            assert!(q.needs_flash(inte, fall, Set));
            assert!(!q.needs_flash(inte, 1, Set));
            assert!(!q.needs_flash(inte + 4, fall, Set));
            assert!(!q.needs_flash(inte, fall, Clr));
            q.write(ctrl, 2 << oe, Set, s);
            assert!(!q.needs_flash(inte, fall, Set));
            q.write(inte - 4, u32::MAX, Normal, s);
            q.write(inte, fall, Set, s);
            assert!(q.needs_flash(ctrl, 2 << oe, Clr));
            q.configure(24, 0x56, s);
            assert_eq!(q.bank.read(inte + 8), fall);
            q.configure(24, 0x5a, s);
            assert_ne!(q.inputs(s) & (1 << (count - 5)), 0);
            q.configure(24, 0xda, s);
            assert!(!q.needs_flash(ctrl, 0, Normal));
            q.write(ctrl, 0, Normal, s);
            assert!(q.pad_needs_flash(24, 0x5a));
            assert!(!q.pad_needs_flash(8, 0x5a));
        }
    }
}
