//! External interrupt and event controller (RM0008 Rev 21 §10.2–10.3).
use crate::merge;
use reg::*;

const LINES: u32 = 0x7_ffff;

/// EXTI register bank and sampled GPIO levels (RM0008 Rev 21 §10.3).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Exti {
    regs: [u32; 6],
    previous: u16,
    selected: [u8; 16],
    event: bool,
    adc_events: u32,
}

impl Exti {
    /// Power-on state; reset sampling is completed by the bus (RM0008 Rev 21 §10.3).
    pub fn new() -> Self {
        Self {
            regs: [0; 6],
            previous: 0,
            selected: [0; 16],
            event: false,
            adc_events: 0,
        }
    }
    /// Implemented writable line bits from STM32F103 SVD (RM0008 Rev 21 §10.3).
    pub fn writable_mask(offset: u32) -> u32 {
        if offset <= PR && offset.is_multiple_of(4) {
            LINES
        } else {
            0
        }
    }
    /// Read a register or zero for reserved offsets (RM0008 Rev 21 §10.3).
    pub fn read(&self, offset: u32) -> u32 {
        self.regs.get((offset / 4) as usize).copied().unwrap_or(0)
    }
    /// Write selected byte lanes, with PR write-one-to-clear and SWIER semantics (RM0008 Rev 21 §10.3.5–6).
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let bits = value & lanes & LINES;
        match offset {
            IMR | EMR | RTSR | FTSR => {
                self.regs[(offset / 4) as usize] = merge(self.read(offset), value, lanes, LINES)
            }
            SWIER => {
                let new = bits & !self.regs[4];
                self.regs[4] |= bits;
                self.regs[5] |= new & self.regs[0];
                self.raise_events(new);
            }
            PR => {
                self.regs[5] &= !bits;
                self.regs[4] &= !bits;
            }
            _ => {}
        }
    }
    /// Sample all muxed GPIO inputs at a bus boundary (RM0008 Rev 21 §10.2.3).
    pub fn sample(&mut self, ports: &[u16; 5], codes: &[u8; 16]) {
        for (line, &code) in codes.iter().enumerate() {
            let level = match code {
                0..=4 => ports[code as usize] & (1 << line) != 0,
                _ => false,
            };
            if self.selected[line] != code {
                // RM0008 Rev 21 does not specify a mux-change edge; rebase the latch to avoid one.
                self.selected[line] = code;
                self.sample_line(line, level, false);
            } else {
                self.sample_line(line, level, true);
            }
        }
    }
    /// Sample only lines selected from a GPIO port whose pads may have changed.
    pub fn sample_port(&mut self, port: usize, levels: u16) {
        let code = port as u8;
        for line in 0..16 {
            if self.selected[line] == code {
                self.sample_line(line, levels & (1 << line) != 0, true);
            }
        }
    }
    fn sample_line(&mut self, line: usize, level: bool, detect_edge: bool) {
        let bit = 1u16 << line;
        let reg_bit = u32::from(bit);
        let was = self.previous & bit != 0;
        if detect_edge
            && level != was
            && ((level && self.regs[2] & reg_bit != 0) || (!level && self.regs[3] & reg_bit != 0))
        {
            // PR latches a selected edge even when IMR masks its interrupt (§10.3.6).
            self.regs[5] |= reg_bit;
            self.raise_events(reg_bit);
        }
        self.previous = (self.previous & !bit) | if level { bit } else { 0 };
    }
    /// Rebase the edge latch on reset, so a held pad is not a new edge (RM0008 Rev 21 §10.2.3).
    pub fn reset_sample(&mut self, ports: &[u16; 5]) {
        self.sample(ports, &[0; 16]);
    }
    fn raise_events(&mut self, lines: u32) {
        let active = lines & self.regs[1];
        self.event |= active != 0;
        self.adc_events |= active & ((1 << 11) | (1 << 15));
    }
    pub(crate) fn take_adc_events(&mut self) -> u32 {
        std::mem::take(&mut self.adc_events)
    }
    pub(crate) fn alarm(&mut self, line: u32, rising: bool) {
        if self.read(if rising { RTSR } else { FTSR }) & line != 0 {
            self.regs[5] |= line;
            self.event |= self.regs[1] & line != 0;
        }
    }
    /// Return and clear external event output (DDI 0403E B1.5.18).
    pub fn take_event(&mut self) -> bool {
        std::mem::take(&mut self.event)
    }
    /// IRQ level for a line group, from pending and interrupt mask (RM0008 Rev 21 §10.2.3).
    pub fn irq(&self, lines: u32) -> bool {
        self.regs[0] & self.regs[5] & lines != 0
    }
}

impl Default for Exti {
    fn default() -> Self {
        Self::new()
    }
}

/// Register offsets (RM0008 §10.3).
pub mod reg {
    pub const IMR: u32 = 0;
    pub const EMR: u32 = 4;
    pub const RTSR: u32 = 8;
    pub const FTSR: u32 = 12;
    pub const SWIER: u32 = 16;
    pub const PR: u32 = 20;
}

impl Exti {
    /// Medium-density vector assignments (RM0008 Table 63).
    pub fn irq_level(&self, irq: usize) -> bool {
        self.irq(match irq {
            1 => 1 << 16,
            6..=10 => 1 << (irq - 6),
            23 => 0x3e0,
            40 => 0xfc00,
            41 => 1 << 17,
            42 => 1 << 18,
            _ => 0,
        })
    }
}
