use super::*;
use essiun_cortex_m::v6m::pmsav6::Pmsa;
use essiun_cortex_m::v6m::protection::{ProtectedBus, ProtectedPort};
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

impl ProtectedPort<MasterId, 8> for ScsBus<'_> {
    fn mpu(&self) -> &Pmsa<8> {
        self.0.nvic.mpu()
    }

    fn code_cached(&mut self, pc: u32, width: u32) {
        self.0.bus.mark_code(pc, width);
    }
}

impl ScsBus<'_> {
    pub(super) fn protected(self, cpu: &CpuState) -> ProtectedBus<Self, MasterId, 8> {
        let negative = self.0.nvic.negative_priority();
        ProtectedBus::new(self, cpu, negative)
    }
}

#[inline(never)]
pub(super) fn step(
    cache: &mut DecodeCache,
    cpu: &mut CpuState,
    bus: SystemBus<'_>,
    master: &MasterId,
) -> Result<(), CpuError> {
    let mut bus = ScsBus(bus).protected(cpu);
    let (insn, width) = bus.fetch(cache, cpu.pc, master)?;
    execute_checked(cpu, &mut bus, master, &insn, width)
}
