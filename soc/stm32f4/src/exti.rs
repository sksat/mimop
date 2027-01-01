//! External interrupt and event controller (RM0383 §10.2–10.3).
use crate::merge;

const LINES: u32 = 0x7f_ffff;

/// EXTI register bank and sampled GPIO levels (RM0383 §10.3).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Exti {
    regs: [u32; 6],
    previous: u16,
    selected: [u8; 16],
    event: bool,
}

impl Exti {
    /// Power-on state; reset sampling is completed by the bus (RM0383 §10.3).
    pub fn new() -> Self {
        Self {
            regs: [0; 6],
            previous: 0,
            selected: [0; 16],
            event: false,
        }
    }
    /// Implemented writable line bits from STM32F411 SVD (RM0383 §10.3).
    pub fn writable_mask(offset: u32) -> u32 {
        if offset <= 0x14 && offset.is_multiple_of(4) {
            LINES
        } else {
            0
        }
    }
    /// Read a register or zero for reserved offsets (RM0383 §10.3).
    pub fn read(&self, offset: u32) -> u32 {
        self.regs.get((offset / 4) as usize).copied().unwrap_or(0)
    }
    /// Write selected byte lanes, with PR write-one-to-clear and SWIER semantics (RM0383 §10.3.5–6).
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let bits = value & lanes & LINES;
        match offset {
            0 | 4 | 8 | 12 => {
                self.regs[(offset / 4) as usize] = merge(self.read(offset), value, lanes, LINES)
            }
            16 => {
                let new = bits & !self.regs[4];
                self.regs[4] |= bits;
                self.regs[5] |= new & self.regs[0];
                self.event |= new & self.regs[1] != 0;
            }
            20 => {
                self.regs[5] &= !bits;
                self.regs[4] &= !bits;
            }
            _ => {}
        }
    }
    pub(crate) fn rtc(&mut self, old: u32, new: u32) {
        let edges = (!old & new & self.regs[2]) | (old & !new & self.regs[3]);
        self.regs[5] |= edges;
        self.event |= edges & self.regs[1] != 0;
    }
    pub(crate) fn adc_lines(&self) -> [(u8, bool); 3] {
        [11, 15, 9].map(|i| (self.selected[i], self.previous & (1 << i) != 0))
    }
    /// Sample all muxed GPIO inputs at a bus boundary (RM0383 §10.2.3).
    pub fn sample(&mut self, ports: &[u16; 6], codes: &[u8; 16]) {
        for (line, &code) in codes.iter().enumerate() {
            let level = match code {
                0..=4 => ports[code as usize] & (1 << line) != 0,
                7 => ports[5] & (1 << line) != 0,
                _ => false,
            };
            if self.selected[line] != code {
                // RM0383 does not specify a mux-change edge; rebase the latch to avoid one.
                self.selected[line] = code;
                self.sample_line(line, level, false);
            } else {
                self.sample_line(line, level, true);
            }
        }
    }
    /// Sample only lines selected from a GPIO port whose pads may have changed.
    pub fn sample_port(&mut self, port: usize, levels: u16) {
        let code = if port == 5 { 7 } else { port as u8 };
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
            self.event |= self.regs[1] & reg_bit != 0;
        }
        self.previous = (self.previous & !bit) | if level { bit } else { 0 };
    }
    /// Rebase the edge latch on reset, so a held pad is not a new edge (RM0383 §10.2.3).
    pub fn reset_sample(&mut self, ports: &[u16; 6]) {
        self.sample(ports, &[0; 16]);
    }
    /// Return and clear external event output (DDI 0403E B1.5.18).
    pub fn take_event(&mut self) -> bool {
        std::mem::take(&mut self.event)
    }
    /// IRQ level for a line group, from pending and interrupt mask (RM0383 §10.2.3).
    pub fn irq(&self, lines: u32) -> bool {
        self.regs[0] & self.regs[5] & lines != 0
    }
}

impl Default for Exti {
    fn default() -> Self {
        Self::new()
    }
}
