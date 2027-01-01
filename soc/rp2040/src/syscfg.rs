//! RP2040 system configuration registers.

use crate::bus::WriteKind;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Syscfg {
    pub(crate) memory: mimop_rp_common::syscfg::Retention,
    pub(crate) inputs: mimop_rp_common::syscfg::Synchronizer,
    registers: [u32; 8],
}

impl Default for Syscfg {
    fn default() -> Self {
        Self {
            memory: Default::default(),
            inputs: Default::default(),
            registers: [0, 0, 0x1000_0000, 0, 0, 0x66, 0, 0],
        }
    }
}

impl Syscfg {
    pub fn targetsel(&self, core: usize) -> u32 {
        assert!(core < 2);
        0x01002927 | (self.registers[2] << (4 - 4 * core) & 0xf0000000)
    }
    pub fn swd_inputs(&self, core: usize, swclk: bool, swdi: bool) -> (bool, bool) {
        assert!(core < 2);
        let d = self.registers[5] >> (core * 4);
        if d & 8 != 0 {
            (d & 4 != 0, d & 2 != 0)
        } else {
            (swclk, swdi)
        }
    }
    pub fn set_swdo(&mut self, core: usize, level: bool) {
        assert!(core < 2);
        let bit = 1 << (core * 4);
        self.registers[5] = (self.registers[5] & !bit) | if level { bit } else { 0 };
    }
    pub(crate) fn halted(&mut self, h: [bool; 2]) {
        self.registers[2] = (self.registers[2] & !3) | h[0] as u32 | ((h[1] as u32) << 1);
    }

    pub fn contains(addr: u32) -> bool {
        (0x4000_4000..0x4000_8000).contains(&addr)
    }

    pub(crate) fn fifo_nmi(&self) -> bool {
        (self.registers[0] | self.registers[1]) & (3 << 15) != 0
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn read(&self, addr: u32) -> u32 {
        self.registers
            .get(((addr & 0xfff) / 4) as usize)
            .copied()
            .unwrap_or(0)
    }

    pub fn write(&mut self, addr: u32, value: u32, kind: WriteKind) {
        let offset = addr & 0xfff;
        if offset < 0x20 {
            let index = (offset / 4) as usize;
            let mask = [u32::MAX, u32::MAX, 0xff000000, 0x3fffffff, 63, 0xee, 255, 0][index];
            self.registers[index] =
                (self.registers[index] & !mask) | (kind.apply(self.registers[index], value) & mask);
        }
    }
}

#[test]
fn debug_drive_is_independent_per_dap() {
    // RP2040 §§2.3.4, 2.21, Table 367.
    let mut c = Syscfg::default();
    assert_eq!(c.targetsel(1), 0x11002927);
    c.write(8, 0x30000000, WriteKind::Normal);
    assert_eq!(c.targetsel(1), 0x31002927);
    c.write(20, 0xa0, WriteKind::Normal);
    assert_eq!(c.swd_inputs(0, true, false), (true, false));
    assert_eq!(c.swd_inputs(1, true, false), (false, true));
    c.set_swdo(1, true);
    c.write(20, 0, WriteKind::Normal);
    assert_eq!(c.read(20), 16);
}
