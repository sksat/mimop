//! RP2350 SYSCFG register block.

use mimop_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4000_8000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Syscfg {
    pub(crate) memory: mimop_rp_common::syscfg::Retention,
    pub(crate) inputs: mimop_rp_common::syscfg::Synchronizer,
    regs: [u32; 6],
}

impl Default for Syscfg {
    fn default() -> Self {
        Self {
            memory: Default::default(),
            inputs: Default::default(),
            regs: [0, 0, 0, 6, 0, 0],
        }
    }
}

impl Syscfg {
    pub fn swd_inputs(&self, swclk: bool, swdi: bool) -> (bool, bool) {
        let d = self.regs[3];
        if d & 8 != 0 {
            (d & 4 != 0, d & 2 != 0)
        } else {
            (swclk, swdi)
        }
    }
    pub fn set_swdo(&mut self, level: bool) {
        self.regs[3] = self.regs[3] & !1 | level as u32;
    }
    pub(crate) fn halted(&mut self, core: usize, halted: bool) {
        self.regs[0] = self.regs[0] & !(1 << core) | ((halted as u32) << core);
    }

    pub fn read(&self, off: u32) -> u32 {
        self.regs.get((off / 4) as usize).copied().unwrap_or(0)
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind) {
        if off <= 0x14 {
            let mask = [0, u32::MAX, 0xff00_ffff, 0xe, 0x1fff, 0xff][(off / 4) as usize];
            let r = &mut self.regs[(off / 4) as usize];
            *r = (*r & !mask) | (kind.apply(*r, val) & mask);
        }
    }
}

#[test]
fn debug_attach_selects_internal_drive() {
    // RP2350 §§3.5.5, 12.15.2.
    let mut c = Syscfg::default();
    assert_eq!(c.swd_inputs(false, false), (false, false));
    c.write(12, 12, WriteKind::Normal);
    assert_eq!(c.swd_inputs(false, true), (true, false));
    c.set_swdo(true);
    c.write(12, 0, WriteKind::Normal);
    assert_eq!(c.read(12), 1);
}
