use super::*;
use crate::cpu::{ExecMode, decode};
use essiun_cortex_m::v6m::pmsav6::{Access, default_map_xn};
use execute::CpuError;

impl Rp2040System {
    pub(super) fn protection_bits(&self) -> u8 {
        let flags = |c: &Core| u8::from(c.scs.mpu().enabled()) << 1 | (c.cpu.control & 1) << 2;
        flags(&self.core0) | flags(&self.core1) << 2
    }
    /// Call after directly changing either core's CPU CONTROL or MPU registers
    /// so the next instruction uses the new access permissions.
    pub fn refresh_protection(&mut self) {
        self.bus.set_protection(self.protection_bits());
    }

    #[cold]
    pub(super) fn flush_dirty(&mut self) {
        if self.bus.take_code_dirty() {
            self.flush_code_caches();
        }
    }

    #[cold]
    pub(super) fn invalid_mpu(&mut self, core: usize, message: &str) {
        let pc = if core == 0 {
            self.core0.cpu.pc
        } else {
            self.core1.cpu.pc
        };
        self.halt_reason = Some(format!(
            "{message} at core {core} PC={pc:#010x}, tick={}",
            self.current_tick.0
        ));
        self.halted = true;
        self.effects.batch_break = true;
    }
}

// DDI 0419E D3.6.1 reserves the v7-M fault registers. Tock's common
// HardFault handler snapshots them even on M0+, where no syndrome exists.
pub(super) fn ppb_fallback(scs: &RpScs, address: u32) -> Option<u32> {
    match address {
        0xe000_ed28 | 0xe000_ed2c | 0xe000_ed34 | 0xe000_ed38 | 0xe000_ed3c => Some(0),
        _ => scs.read_mpu(address),
    }
}

/// Whether [`ScsBus`] can complete an access that the ordinary bus reported as unmapped.
pub(super) fn in_scs_fallback(address: u32) -> bool {
    matches!(address, 0xe000_ed28..=0xe000_ed3f | 0xe000_ed90..=0xe000_eda3)
}

/// Adds the MPU registers to the CPU's bus. The unchecked step reaches it only
/// by replaying an instruction that failed as unmapped, so the bus that the
/// fused loops inline knows nothing of the MPU.
pub(super) struct ScsBus<'a>(pub(super) SystemBus<'a>);

impl BusAccessor<MasterId> for ScsBus<'_> {
    fn read8(&mut self, ctx: &MasterId, address: u32) -> Result<u8, BusError> {
        self.0.read8(ctx, address)
    }
    fn write8(&mut self, ctx: &MasterId, address: u32, value: u8) -> Result<(), BusError> {
        self.0.write8(ctx, address, value)
    }
    fn read16(&mut self, ctx: &MasterId, address: u32) -> Result<u16, BusError> {
        self.0.read16(ctx, address)
    }
    fn write16(&mut self, ctx: &MasterId, address: u32, value: u16) -> Result<(), BusError> {
        self.0.write16(ctx, address, value)
    }
    fn read32(&mut self, ctx: &MasterId, address: u32) -> Result<u32, BusError> {
        self.0
            .read32(ctx, address)
            .or_else(|e| ppb_fallback(self.0.nvic, address).ok_or(e))
    }
    fn write32(&mut self, ctx: &MasterId, address: u32, value: u32) -> Result<(), BusError> {
        let bus = &mut self.0;
        let Err(e) = bus.write32(ctx, address, value) else {
            return Ok(());
        };
        match bus.nvic.write_mpu(address, value) {
            Ok(true) => {
                bus.bus.set_mpu(bus.core_id, bus.nvic.mpu().enabled());
                Ok(())
            }
            Ok(false) => Err(e),
            Err(message) => {
                bus.effects.mpu_error = Some(message);
                // Lenient MMIO absorbs unmapped writes, which would hide the halt.
                Err(BusError::AccessViolation { address })
            }
        }
    }
}

pub(super) struct ProtectedBus<'a> {
    inner: ScsBus<'a>,
    privileged: bool,
    negative: bool,
}
impl<'a> ProtectedBus<'a> {
    pub(super) fn new(inner: SystemBus<'a>, cpu: &CpuState) -> Self {
        Self {
            privileged: cpu.mode == ExecMode::Handler || cpu.control & 1 == 0,
            negative: inner.nvic.negative_priority(),
            inner: ScsBus(inner),
        }
    }
    fn check(&self, address: u32, size: u32, access: Access) -> Result<(), BusError> {
        if address & (size - 1) != 0 {
            return Err(BusError::Alignment {
                address,
                width: if size == 2 {
                    AccessWidth::HalfWord
                } else {
                    AccessWidth::Word
                },
            });
        }
        if !self.privileged && (0xe0000000..0xe0100000).contains(&address) {
            return Err(BusError::PrivilegeViolation { address });
        }
        if !self
            .inner
            .0
            .nvic
            .mpu()
            .permits(address, size, access, self.privileged, self.negative)
        {
            return Err(BusError::AccessViolation { address });
        }
        Ok(())
    }
    fn execute_permission(&self, address: u32) -> Result<(), CpuError> {
        if address >= 0xe0000000 {
            return Err(CpuError::ExecuteNever { address });
        }
        Ok(self.check(address, 2, Access::Execute)?)
    }
    pub(super) fn fetch(
        &mut self,
        cache: &mut DecodeCache,
        pc: u32,
        master: &MasterId,
    ) -> Result<(DecodedInsn, u32), CpuError> {
        self.execute_permission(pc)?;
        if let Some((insn, width)) = cache.lookup(pc) {
            if width == 4 {
                self.execute_permission(pc + 2)?;
            }
            return Ok((insn.clone(), width));
        }
        let first = self.inner.read16(master, pc)?;
        let second = if decode::is_32bit_prefix(first) {
            self.execute_permission(pc + 2)?;
            Some(self.inner.read16(master, pc + 2)?)
        } else {
            None
        };
        let insn = decode::decode(first, second).map_err(CpuError::DecodeError)?;
        let width = insn.width();
        // An unchecked cache hit after disabling the MPU trusts both halfwords.
        if !default_map_xn(pc) && (width == 2 || !default_map_xn(pc + 2)) {
            self.inner.0.bus.mark_code(pc, width);
            cache.insert(pc, insn.clone(), width);
        }
        Ok((insn, width))
    }
}

impl BusAccessor<MasterId> for ProtectedBus<'_> {
    fn read8(&mut self, ctx: &MasterId, address: u32) -> Result<u8, BusError> {
        self.check(address, 1, Access::Read)?;
        self.inner.read8(ctx, address)
    }
    fn write8(&mut self, ctx: &MasterId, address: u32, value: u8) -> Result<(), BusError> {
        self.check(address, 1, Access::Write)?;
        self.inner.write8(ctx, address, value)
    }
    fn read16(&mut self, ctx: &MasterId, address: u32) -> Result<u16, BusError> {
        self.check(address, 2, Access::Read)?;
        self.inner.read16(ctx, address)
    }
    fn write16(&mut self, ctx: &MasterId, address: u32, value: u16) -> Result<(), BusError> {
        self.check(address, 2, Access::Write)?;
        self.inner.write16(ctx, address, value)
    }
    fn read32(&mut self, ctx: &MasterId, address: u32) -> Result<u32, BusError> {
        self.check(address, 4, Access::Read)?;
        self.inner.read32(ctx, address)
    }
    fn write32(&mut self, ctx: &MasterId, address: u32, value: u32) -> Result<(), BusError> {
        self.check(address, 4, Access::Write)?;
        self.inner.write32(ctx, address, value)
    }
}

#[inline(never)]
pub(super) fn step(
    cache: &mut DecodeCache,
    cpu: &mut CpuState,
    bus: SystemBus<'_>,
    master: &MasterId,
) -> Result<(), CpuError> {
    let mut bus = ProtectedBus::new(bus, cpu);
    let (insn, width) = bus.fetch(cache, cpu.pc, master)?;
    execute_checked(cpu, &mut bus, master, &insn, width)
}

pub(super) fn execute_checked(
    cpu: &mut CpuState,
    bus: &mut impl BusAccessor<MasterId>,
    master: &MasterId,
    insn: &DecodedInsn,
    width: u32,
) -> Result<(), CpuError> {
    let saved = execute::is_multiword(insn).then(|| cpu.reg.clone());
    let result = execute::execute_decoded(cpu, bus, master, insn, width);
    if let Some(reg) = saved
        && matches!(
            result,
            Err(CpuError::BusError(
                BusError::AccessViolation { .. }
                    | BusError::PrivilegeViolation { .. }
                    | BusError::Alignment { .. }
            ))
        )
    {
        cpu.reg = reg;
    }
    result
}
