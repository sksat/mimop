//! ACCESSCTRL configuration, RP2350 datasheet §10.6. Chip reset clears it;
//! the CFGRESET command clears configuration without clearing LOCK.
//! Hazard3 checks bus permissions in system::riscv. Arm and DMA check USBCTRL.
use mimop_rp_common::write_kind::WriteKind;
const RESET: [u32; 64] = [
    0x04, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xb8, 0xb8, 0xff, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc,
    0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xfc, 0xb8, 0xb8, 0xf8, 0xb8,
    0xb8, 0xb8, 0xb8, 0xb8, 0xb8, 0xb8, 0xb8, 0xb8, 0xb8, 0xb8, 0xf8, 0x00, 0x00, 0x00, 0x00, 0x00,
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Accessctrl {
    regs: Vec<u32>,
}
impl Default for Accessctrl {
    fn default() -> Self {
        let mut regs = vec![0; 256];
        regs[..RESET.len()].copy_from_slice(&RESET);
        Self { regs }
    }
}
impl Accessctrl {
    // §10.6.3 USBCTRL gates both the register bank and DPRAM.
    pub(crate) fn usb_arm_allowed(&self, core: u32, privileged: bool) -> bool {
        let secure = core != 1 || self.read(4) & 2 == 0;
        let permission = if privileged { 8 } else { 12 };
        self.usb_allowed((1 << (4 + core)) | if secure { permission } else { permission >> 2 })
    }
    pub(crate) fn usb_dma_allowed(&self) -> bool {
        // DMA channels use their Secure Privileged reset level (§10.6.2).
        self.usb_allowed((1 << 6) | (1 << 3))
    }
    fn usb_allowed(&self, required: u32) -> bool {
        self.read(0x48) & required == required
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs[(off as usize) / 4]
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        if value >> 16 != 0xacce || self.regs[0] & 1 != 0 {
            return;
        }
        let idx = (off / 4) as usize;
        let data = value & 0xffff;
        match off {
            0 => self.regs[0] |= data & 0x0b,
            8 => {
                if data & 1 != 0 {
                    let lock = self.regs[0];
                    let force = self.regs[1];
                    *self = Self::default();
                    self.regs[0] = lock;
                    self.regs[1] = force;
                }
            }
            _ => self.regs[idx] = kind.apply(self.regs[idx], data),
        }
    }
}
impl mimop_core::state::RestoreState for Accessctrl {
    fn validate_restored(&self) -> Result<(), mimop_core::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn password_cfgreset_and_lock() {
        let mut a = Accessctrl::default();
        assert_eq!(a.read(0), 4);
        assert_eq!(a.read(0x14), 0xff);
        a.write(0x14, 0, WriteKind::Normal);
        assert_eq!(a.read(0x14), 0xff);
        a.write(0x14, 0xacce_0001, WriteKind::Normal);
        assert_eq!(a.read(0x14), 1);
        a.write(8, 0xacce_0001, WriteKind::Normal);
        assert_eq!(a.read(8), 0);
        assert_eq!(a.read(0x14), 0xff);
        a.write(0, 0xacce_0001, WriteKind::Normal);
        a.write(0x14, 0xacce_0001, WriteKind::Normal);
        assert_eq!(a.read(0x14), 0xff);
    }
}
