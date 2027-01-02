//! RP2350 §3.7.4.12, tables 124–126. Each processor has a local CTI.
use super::*;

#[test]
fn pulse_and_acknowledge() {
    let mut t = Target::new(Rp2350System::new(), u64::MAX);
    t.write_word(0, DHCSR_ADDR, 0xa05f0001);
    t.write_word(0, BASE, 1);
    t.write_word(0, BASE + 0xa0, 4);
    t.write_word(0, BASE + 0x1c, 4);
    assert!(t.is_halted(0));
    assert_eq!(t.word(0, BASE + 0x134), 1);
    assert_eq!(t.word(1, BASE + 0x134), 0);
    t.resume(0);
    assert!(t.is_halted(0));
    t.write_word(0, BASE + 0x10, 1);
    t.resume(0);
    assert!(!t.is_halted(0));
    t.write_word(0, BASE + 0x24, 4);
    t.cti_event(0, 2);
    assert!(t.is_halted(0));
}

// RP2350 §3.7.4.12, tables 346 and 347. CTIGATE controls propagation.
#[test]
fn gate_masks_channel_outputs() {
    let mut t = Target::new(Rp2350System::new(), u64::MAX);
    assert_eq!(t.word(0, BASE + 0x140), 15);
    t.write_word(0, BASE, 1);
    t.write_word(0, BASE + 0x14, 7);
    t.write_word(0, BASE + 0x140, 0x12);
    assert_eq!(t.word(0, BASE + 0x138), 2);
    assert_eq!(t.word(0, BASE + 0x14), 7);
    assert_eq!(t.word(1, BASE + 0x140), 15);
    t.write_word(0, BASE + 0x18, 2);
    assert_eq!(t.word(0, BASE + 0x138), 0);
}

const BASE: u32 = 0xe0042000;
#[derive(Default)]
pub(super) struct Cti {
    enable: bool,
    app: u32,
    gated: u32,
    input: [u32; 8],
    output: [u32; 8],
    pending: u32,
}
impl Cti {
    pub fn requesting(&self) -> bool {
        self.pending & 1 != 0
    }
    pub fn read(&self, addr: u32) -> u32 {
        match addr - BASE {
            0 => self.enable.into(),
            0x14 => self.app,
            0x20..=0x3c => self.input[(addr as usize >> 2) & 7],
            0xa0..=0xbc => self.output[(addr as usize >> 2) & 7],
            0x134 => self.pending,
            0x138 if self.enable => self.app & !self.gated,
            0x140 => 15 & !self.gated,
            _ => 0,
        }
    }
    fn route(&mut self, channels: u32) -> u32 {
        if !self.enable {
            return 0;
        }
        let mut out = 0;
        for (i, mask) in self.output.iter().enumerate() {
            if channels & mask != 0 {
                out |= 1 << i
            }
        }
        self.pending |= out & 13;
        out
    }
}
impl Target {
    pub(super) fn cti_write(&mut self, i: usize, addr: u32, v: u32) {
        let c = &mut self.cores[i].cti;
        let mut pulse = 0;
        match addr - BASE {
            0 => {
                c.enable = v & 1 != 0;
                if !c.enable {
                    c.pending = 0
                }
            }
            0x10 => c.pending &= !v,
            0x14 => c.app |= v & 15,
            0x18 => c.app &= !v,
            0x1c => pulse = v & 15,
            0x140 => c.gated = !v & 15,
            0x20..=0x30 => c.input[(addr as usize >> 2) & 7] = v & 15,
            0xa0..=0xac => c.output[(addr as usize >> 2) & 7] = v & 15,
            _ => eprintln!("warning: unsupported CTI write at {addr:#x}"),
        }
        self.cti_channels(i, pulse);
    }
    pub(super) fn cti_event(&mut self, i: usize, events: u8) {
        let c = &self.cores[i].cti;
        if !c.enable {
            return;
        }
        let mut channels = 0;
        for (j, mask) in c.input.iter().take(5).enumerate() {
            if events & (1 << j) != 0 {
                channels |= mask
            }
        }
        self.cti_channels(i, channels);
    }
    fn cti_channels(&mut self, i: usize, channels: u32) {
        let enabled = self.access().misc;
        let c = &mut self.cores[i];
        if !enabled || !c.regs.debug_enabled() {
            return;
        }
        let out = c.cti.route(c.cti.app | channels);
        if out & 12 != 0 {
            self.sys.pend_level_irq(40 + i as u8)
        }
        if out & 1 != 0 && !c.halted {
            self.stop(i, 1 << 4)
        } else if out & 2 != 0 && !c.cti.requesting() {
            c.regs.write_dhcsr(DHCSR_DBGKEY | 1);
            c.halted = false;
        }
    }
}
