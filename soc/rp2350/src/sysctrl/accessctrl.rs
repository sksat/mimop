//! ACCESSCTRL configuration, RP2350 datasheet §10.6. Chip reset clears it;
//! the CFGRESET command clears configuration without clearing LOCK.
//! Every bus master asks it before an access (`Access::core_allowed`).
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
    /// See [`Self::open`].
    open: bool,
    /// See [`Self::memories_open`].
    memories_open: bool,
}
/// The master of a write to ACCESSCTRL.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Writer {
    /// Its bit in LOCK.
    lock: u32,
    non_secure: bool,
}
impl Writer {
    pub(crate) const CORE0: Self = Self::core(0, false);
    pub(crate) const fn core(id: u32, non_secure: bool) -> Self {
        Self {
            lock: id,
            non_secure,
        }
    }
    pub(crate) const fn debugger(non_secure: bool) -> Self {
        Self {
            lock: 3,
            non_secure,
        }
    }
}

impl Default for Accessctrl {
    fn default() -> Self {
        let mut regs = vec![0; 256];
        regs[..RESET.len()].copy_from_slice(&RESET);
        Self {
            regs,
            open: true,
            memories_open: true,
        }
    }
}
impl Accessctrl {
    /// Whether both cores reach everything in Secure privileged state, so
    /// that ordinary code needs no check.
    #[inline(always)]
    pub(crate) fn open(&self) -> bool {
        self.open
    }
    /// Whether both cores reach ROM, flash and SRAM in Secure state, also
    /// without privilege.
    #[inline(always)]
    pub(crate) fn memories_open(&self) -> bool {
        self.memories_open
    }
    fn finds_memories_open(&self) -> bool {
        const SECURE_CORES: u32 = 0x3c;
        !self.forces_non_secure(1)
            && self.regs[0x18 / 4..=0x40 / 4]
                .iter()
                .all(|v| v & SECURE_CORES == SECURE_CORES)
    }
    fn finds_open(&self) -> bool {
        const SECURE_PRIVILEGED_CORES: u32 = 0x38;
        !self.forces_non_secure(1)
            && self.regs[5..RESET.len() - 5]
                .iter()
                .all(|v| v & SECURE_PRIVILEGED_CORES == SECURE_PRIVILEGED_CORES)
    }
    /// FORCE_CORE_NS: all accesses of the core are Non-secure on the bus.
    #[inline(always)]
    pub(crate) fn forces_non_secure(&self, core: u32) -> bool {
        core == 1 && self.read(4) & 2 != 0
    }
    /// The permission bits that an access needs. The bit of its level alone
    /// admits privileged accesses, and unprivileged ones need both.
    pub(crate) fn core_allowed(&self, off: u32, core: u32, privileged: bool, ns: bool) -> bool {
        let level = if privileged { 8 } else { 12 } >> if ns { 2 } else { 0 };
        let required = 1 << (4 + core) | level;
        self.read(off) & required == required
    }
    /// As [`Self::core_allowed`], for the privileged accesses of the debugger.
    pub(crate) fn debugger_allowed(&self, off: u32, ns: bool) -> bool {
        let required = 1 << 7 | if ns { 2 } else { 8 };
        self.read(off) & required == required
    }
    pub(crate) fn restrict_xip(&self) -> bool {
        self.read(4) & 2 != 0 || self.read(0x18) & 0x3c != 0x3c
    }

    #[inline]
    pub(crate) fn dma_cpu_level(&self, core: u32, privileged: bool, ns: bool) -> Option<u8> {
        let level = u8::from(!ns) * 2 + u8::from(privileged);
        self.core_allowed(0x44, core, privileged, ns)
            .then_some(level)
    }
    #[inline]
    pub fn dma_local_allowed(&self) -> bool {
        let memory = self.regs[5..=16].iter().fold(0x48, |mask, v| mask & v);
        self.regs[19..=21].iter().fold(memory, |mask, v| mask & v) == 0x48
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs[(off as usize) / 4]
    }
    /// A write by core 0 in Secure privileged state.
    pub fn write(&mut self, off: u32, value: u32, kind: WriteKind) {
        self.write_from(Writer::CORE0, off, value, kind);
    }
    pub(crate) fn write_from(&mut self, by: Writer, off: u32, value: u32, kind: WriteKind) {
        if self.regs[0] >> by.lock & 1 != 0 {
            return;
        }
        if by.non_secure {
            return self.write_nsu(off, value, kind);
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
            _ => {
                let fields = match off {
                    4 => 2,
                    0x14..=0xe8 => 0xff,
                    _ => 0,
                };
                self.regs[idx] = kind.apply(self.regs[idx], data) & fields;
            }
        }
        self.open = self.finds_open();
        self.memories_open = self.finds_memories_open();
    }
    /// Non-secure code may only decide whether its own unprivileged code uses a port that it
    /// can use itself (§10.6.2).
    fn write_nsu(&mut self, off: u32, value: u32, kind: WriteKind) {
        const NSU: u32 = 1;
        const NSP: u32 = 2;
        let register = &mut self.regs[off as usize / 4];
        if off >= 0x14 && value >> 16 == 0xacce && *register & NSP != 0 {
            *register = *register & !NSU | kind.apply(*register, value & 0xffff) & NSU;
        }
    }
}
impl mimop::state::RestoreState for Accessctrl {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.regs.len() != 256
            || self.open != self.finds_open()
            || self.memories_open != self.finds_memories_open()
        {
            return Err(mimop::state::StateError::InvalidState("ACCESSCTRL".into()));
        }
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
        let level = |a: &Accessctrl, core, privileged| {
            a.dma_cpu_level(core, privileged, a.forces_non_secure(core))
        };
        assert_eq!(level(&a, 1, true), Some(3));
        assert!(a.open());
        a.write(4, 0xacce0002, WriteKind::Normal);
        assert!(!a.open());
        assert_eq!(level(&a, 1, true), None);
        a.write(0x44, 0xacce00ff, WriteKind::Normal);
        assert_eq!(level(&a, 1, true), Some(1));
        assert_eq!(level(&a, 1, false), Some(0));
        assert_eq!(level(&a, 0, false), Some(2));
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
