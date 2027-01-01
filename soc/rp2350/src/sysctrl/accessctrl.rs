//! ACCESSCTRL configuration, RP2350 datasheet §10.6. Chip reset clears it;
//! the CFGRESET command clears configuration without clearing LOCK.
//! Hazard3 and DMA check fabric permissions. Arm checks USBCTRL and POWMAN.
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
    pub(crate) fn restrict_xip(&self) -> bool {
        self.read(4) & 2 != 0 || self.read(0x18) & 0x3c != 0x3c
    }

    // §10.6.3 USBCTRL gates both the register bank and DPRAM.
    pub(crate) fn usb_arm_allowed(&self, core: u32, privileged: bool) -> bool {
        let secure = core != 1 || self.read(4) & 2 == 0;
        let permission = if privileged { 8 } else { 12 };
        self.usb_allowed((1 << (4 + core)) | if secure { permission } else { permission >> 2 })
    }
    fn usb_allowed(&self, required: u32) -> bool {
        self.read(0x48) & required == required
    }
    #[inline]
    pub(crate) fn dma_cpu_level(&self, core: u32, privileged: Option<bool>) -> Option<u8> {
        let secure = core == 0 || self.read(4) & 2 == 0;
        let level = u8::from(secure) * 2 + u8::from(privileged.unwrap_or(true));
        let required = (1 << (4 + core)) | [3, 2, 12, 8][level as usize];
        (self.read(0x44) & required == required).then_some(level)
    }
    #[inline]
    pub fn dma_local_allowed(&self) -> bool {
        let memory = self.regs[5..=16].iter().fold(0x48, |mask, v| mask & v);
        self.regs[19..=21].iter().fold(memory, |mask, v| mask & v) == 0x48
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs[(off as usize) / 4]
    }
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        if self.regs[0] & 1 != 0 {
            return;
        }
        // §10.6.3 GPIO_NSMASK0/1 use the upper halfword for GPIOs.
        if matches!(off, 0x0c | 0x10) {
            let mask = if off == 0x0c { u32::MAX } else { 0xff00_ffff };
            let reg = &mut self.regs[off as usize / 4];
            *reg = kind.apply(*reg, value) & mask;
            return;
        }
        if value >> 16 != 0xacce {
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
impl mimop::state::RestoreState for Accessctrl {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;
    // §10.6.2. FORCE_CORE_NS reduces the bus level even for Secure code.
    #[test]
    fn forced_core1_dma_permissions() {
        let mut a = Accessctrl::default();
        assert_eq!(a.dma_cpu_level(1, Some(true)), Some(3));
        a.write(4, 0xacce0002, WriteKind::Normal);
        assert_eq!(a.dma_cpu_level(1, Some(true)), None);
        a.write(0x44, 0xacce00ff, WriteKind::Normal);
        assert_eq!(a.dma_cpu_level(1, Some(true)), Some(1));
        assert_eq!(a.dma_cpu_level(1, Some(false)), Some(0));
        assert_eq!(a.dma_cpu_level(0, Some(false)), Some(2));
    }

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
