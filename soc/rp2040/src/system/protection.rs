use super::*;
use execute::CpuError;
use mimop_cortex_m::v6m::pmsav6::Pmsa;
use mimop_cortex_m::v6m::protection::{ProtectedBus, ProtectedPort};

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

    /// A successful write to cached SRAM code, or a raw memory mutation,
    /// invalidates both cores before their next fetch. This also catches
    /// exception stacking over cached SRAM code.
    #[cold]
    pub(super) fn flush_dirty(&mut self) {
        use crate::bus::StaleCode;
        match self.bus.take_code_dirty() {
            None => {}
            Some(StaleCode::All) => self.flush_code_caches(),
            Some(StaleCode::Flash { start, end }) => {
                for core in [&mut self.core0, &mut self.core1] {
                    let cache = core.as_parts_mut().2;
                    for base in (0x10000000..0x14000000).step_by(0x1000000) {
                        cache.invalidate_range(base + start, base + end);
                    }
                }
                self.finish_code_flush();
            }
            Some(StaleCode::Range { start, end }) => {
                for core in [&mut self.core0, &mut self.core1] {
                    core.as_parts_mut().2.invalidate_range(start, end);
                }
                // Every SRAM byte of a valid entry in either cache must stay in a
                // marked line. Instructions that straddle an end of the range are
                // gone too, so only the marks of their other lines are left over.
                self.bus.unmark_code_lines(start, end);
                self.finish_code_flush();
            }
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
pub(super) struct ScsBus<'a, const WATCH: bool = true>(pub(super) CpuBus<'a, WATCH>);

impl<const WATCH: bool> BusAccessor<MasterId> for ScsBus<'_, WATCH> {
    fn before_transfer(
        &mut self,
        ctx: &MasterId,
        address: u32,
        words: u32,
    ) -> Result<(), BusError> {
        self.0.before_transfer(ctx, address, words)
    }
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
    #[inline(always)]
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

impl<const WATCH: bool> ProtectedPort<MasterId, 8> for ScsBus<'_, WATCH> {
    fn mpu(&self) -> &Pmsa<8> {
        self.0.nvic.mpu()
    }

    fn fetch_ends_batch(&self) -> bool {
        self.0.effects.batch_break
    }

    fn code_cached(&mut self, pc: u32, width: u32) {
        self.0.bus.mark_code(pc, width);
    }
}

impl<const WATCH: bool> ScsBus<'_, WATCH> {
    pub(super) fn protected(self, cpu: &CpuState) -> ProtectedBus<Self, MasterId, 8> {
        let negative = self.0.nvic.negative_priority();
        ProtectedBus::new(self, cpu, negative)
    }
}

#[inline(never)]
pub(super) fn step<const WATCH: bool>(
    cache: &mut DecodeCache,
    cpu: &mut CpuState,
    bus: CpuBus<'_, WATCH>,
    master: &MasterId,
) -> Result<(), CpuError> {
    let mut bus = ScsBus(bus).protected(cpu);
    let (insn, width) = bus.fetch(cache, cpu.pc, master)?;
    execute_checked(cpu, &mut bus, master, &insn, width)
}

/// How the fused loop's CPU reaches the bus. The rest of the loop is shared
/// and works on the [`SystemBus`] underneath.
pub(super) trait CpuView<'a, const CHECKED: bool>: Sized {
    type Bus: BusAccessor<MasterId>;
    fn open(self, cpu: &CpuState) -> Self::Bus;
    fn system(bus: &mut Self::Bus) -> &mut Self;
    fn decode<'c>(
        bus: &mut Self::Bus,
        cache: &'c mut DecodeCache,
        cpu: &CpuState,
        master: &MasterId,
    ) -> Result<(&'c DecodedInsn, u32, bool), CpuError>;
}

impl<'a> CpuView<'a, false> for QuietBus<'a> {
    type Bus = Self;

    fn open(self, _: &CpuState) -> Self {
        self
    }
    fn system(bus: &mut Self) -> &mut Self {
        bus
    }
    fn decode<'c>(
        bus: &mut Self,
        cache: &'c mut DecodeCache,
        cpu: &CpuState,
        master: &MasterId,
    ) -> Result<(&'c DecodedInsn, u32, bool), CpuError> {
        cached_decode(cache, cpu, bus, master)
    }
}

impl<'a> CpuView<'a, true> for QuietBus<'a> {
    type Bus = ProtectedBus<ScsBus<'a, false>, MasterId, 8>;

    // The permission windows inside may be as old as this call: a write to the
    // MPU breaks the batch, a CONTROL write raises a request, and exceptions
    // are entered and left in the tick tail.
    fn open(self, cpu: &CpuState) -> Self::Bus {
        ScsBus(self).protected(cpu)
    }
    fn system(bus: &mut Self::Bus) -> &mut Self {
        &mut bus.inner_mut().0
    }
    fn decode<'c>(
        bus: &mut Self::Bus,
        cache: &'c mut DecodeCache,
        cpu: &CpuState,
        master: &MasterId,
    ) -> Result<(&'c DecodedInsn, u32, bool), CpuError> {
        #[cfg(debug_assertions)]
        {
            let negative = bus.inner_mut().0.nvic.negative_priority();
            bus.assert_context(cpu, negative);
        }
        bus.fetch_batch(cache, cpu.pc, master)
    }
}
