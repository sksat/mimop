//! Single-core Cortex-M0+ machine. One instruction consumes one HCLK tick.
mod debug;
use crate::elf::{ElfError, ElfLoadResult};
use crate::gpio::PortId;
use crate::state::SleepKind;
use crate::{bus::Stm32g071Bus, snapshot::Snapshot};
use crate::{
    i2c::{I2cComponent, I2cId, I2cPort},
    spi::{SpiComponent, SpiId, SpiPort},
};
use mimop::lenient_mmio::{LenientMmio, LenientPolicy, MmioPolicy};
use mimop::{
    board::{FaultPolicy, OpLimitPolicy},
    bus::{AccessWidth, BusAccessKind, BusAccessor, BusError},
    time::Tick,
};
use mimop_cortex_m::v6m::{
    self, CortexM0Plus, CpuState,
    decode_cache::DecodeCache,
    exception::{self, ExceptionError, ReturnOutcome},
    execute::CpuError,
    fault::{self, FaultOutcome, SvcOutcome},
    pmsav6::Pmsa,
    protection::{ProtectedBus, ProtectedPort, execute_checked, ppb_fallback},
    scs::{Exception, Scs},
};

impl mimop::state::SaveState for Stm32g071System {
    fn save_state_with(
        &self,
        codec: mimop::state::StateCodec,
    ) -> Result<Vec<u8>, mimop::state::StateError> {
        mimop::state::encode_state_with(
            mimop::state::StateMeta {
                id: "mimop-stm32g071",
                variant: &[],
                schema_version: crate::state::STM32G071_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &self.to_state()?,
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), mimop::state::StateError> {
        let (_, state) = mimop::state::decode_state(
            bytes,
            "mimop-stm32g071",
            crate::state::STM32G071_STATE_SCHEMA_VERSION,
        )?;
        let mut restored = Self::from_state(state)?;
        restored.debug = std::mem::take(&mut self.debug);
        restored.debug.clear_skip();
        *self = restored;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::state::SaveState;

    const BUS_HALT: &str = "unsupported STM32G071 factory calibration write";

    #[test]
    fn cold_loop_stays_resident() {
        // Period 31 distinguishes aliases at both 8 and 16 KiB.
        let mut code: Vec<u16> = (0..12 * 1024).map(|i| 0x3001 + i % 31).collect();
        code.push(0x4738); // BX r7
        let bytes: Vec<_> = code.iter().flat_map(|op| op.to_le_bytes()).collect();
        const SRAM: u32 = 0x2000_0000;
        let mut sys = Stm32g071System::new(None);
        sys.bus.load_sram(0, &bytes);
        sys.cpu.pc = SRAM;
        sys.cpu.r[7] = SRAM | 1;
        sys.run_until(mimop::time::Tick(code.len() as u64));
        assert_eq!(sys.cpu.pc, SRAM);
        let cache = &sys.cache;
        for i in 0..code.len() {
            let pc = SRAM + 2 * i as u32;
            assert!(cache.lookup(pc).is_some(), "miss at {pc:#x}");
        }
    }

    #[test]
    fn bus_halt_wins_after_op_limit_policy() {
        for (policy, warnings) in [(OpLimitPolicy::Strict, 0), (OpLimitPolicy::Warn, 1)] {
            let mut system = Stm32g071System::new(None);
            system.set_op_limit_policy(policy);
            system.bus.load_flash(0, &0xbf00u16.to_le_bytes());
            system.cpu.pc = 0x0800_0000;
            system.bus.write32(&(), 0x4002_100c, 0x3000_0802).unwrap();
            system.bus.write32(&(), 0x4002_1000, 0x0100_0500).unwrap();
            system.bus.write32(&(), 0x4002_1008, 2).unwrap();
            system.bus.write16(&(), 0x1fff_75aa, 0).unwrap();
            assert!(system.bus.has_op_limits());
            assert_eq!(system.bus.halt_reason(), Some(BUS_HALT));

            system.execute_cached();
            assert_eq!(system.halt_reason(), Some(BUS_HALT));
            assert_eq!(system.op_limit_warnings().len(), warnings);
            assert!(!system.bus.has_op_limits());
        }
    }

    #[test]
    fn pending_bus_halt_round_trips() {
        let mut source = Stm32g071System::new(None);
        source.bus.write16(&(), 0x1fff_75aa, 0).unwrap();
        let mut restored = Stm32g071System::new(None);
        restored
            .restore_state(&source.save_state().unwrap())
            .unwrap();
        assert_eq!(restored.bus.halt_reason(), Some(BUS_HALT));
        assert!(restored.bus.attention_pending());
        restored.execute_cached();
        assert_eq!(restored.halt_reason(), Some(BUS_HALT));
    }
}

#[cfg(test)]
mod state_validation_tests {
    use super::*;
    use mimop::state::{SaveState, StateError, StateMeta, encode_state};

    #[test]
    fn invalid_mpu_region_is_rejected_without_mutation() {
        let source = Stm32g071System::new(None);
        let mut state = source.to_state().unwrap();
        state.scs.write_mpu(0xe000_ed94, 5).unwrap();
        state.scs.write_mpu(0xe000_ed98, 7).unwrap();
        // Bypass register-write validation to simulate a corrupt saved RNR.
        let mut bank = postcard::to_allocvec(&state.scs).unwrap();
        let offset = bank.len() - postcard::to_allocvec(state.scs.mpu()).unwrap().len();
        assert_eq!(&bank[offset..offset + 2], &[5, 7]);
        bank[offset + 1] = 8;
        state.scs = postcard::from_bytes(&bank).unwrap();
        let bytes = encode_state(
            StateMeta {
                id: "mimop-stm32g071",
                variant: &[],
                schema_version: crate::state::STM32G071_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &state,
        )
        .unwrap();
        let mut target = Stm32g071System::new(None);
        let before = target.save_state().unwrap();
        assert!(matches!(
            target.restore_state(&bytes),
            Err(StateError::InvalidState(_))
        ));
        assert_eq!(target.save_state().unwrap(), before);
    }

    #[test]
    fn invalid_lenient_register_key_is_rejected_without_mutation() {
        let mut source = Stm32g071System::new(None);
        source.set_mmio_policy(MmioPolicy::Lenient);
        let mut state = source.to_state().unwrap();
        state.lenient_mmio = Some(mimop::lenient_mmio::LenientMmioState {
            values: [(0x4002_0400, 0x1234)].into(),
            warnings: vec![],
        });
        let bytes = encode_state(
            StateMeta {
                id: "mimop-stm32g071",
                variant: &[],
                schema_version: crate::state::STM32G071_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &state,
        )
        .unwrap();
        let mut target = Stm32g071System::new(None);
        let before = target.save_state().unwrap();
        assert!(matches!(
            target.restore_state(&bytes),
            Err(StateError::InvalidState(_))
        ));
        assert_eq!(target.save_state().unwrap(), before);
    }
}
struct CpuBus<'a> {
    bus: &'a mut Stm32g071Bus,
    lenient_mmio: Option<&'a mut LenientMmio>,
    scs: &'a mut Scs<32, Pmsa<8>>,
    now: u64,
    pc: u32,
    suppress_warnings: bool,
    ipsr: u8,
    mpu_error: Option<&'static str>,
    unsupported_scs: Option<&'static str>,
    fetching: bool,
    touched_mmio: bool,
    code_write: bool,
}
impl CpuBus<'_> {
    fn ends_batch(
        &mut self,
        cache: &mut DecodeCache,
        cpu: &CpuState<CortexM0Plus>,
        before_mask: bool,
        result: &Result<(), CpuError>,
    ) -> bool {
        if self.code_write {
            if let Some((start, end)) = self.bus.take_sram_writes() {
                cache.invalidate_range(start, end);
            }
            self.code_write = false;
        }
        // Both recorded halt reasons come from PPB accesses, which set touched_mmio.
        result.is_err() || self.touched_mmio || cpu.has_requests() || before_mask != cpu.primask
    }

    #[inline(never)]
    fn read(&mut self, a: u32, size: usize) -> Result<u32, BusError> {
        if a & (size as u32 - 1) != 0 {
            return Err(BusError::Alignment {
                address: a,
                width: match size {
                    1 => AccessWidth::Byte,
                    2 => AccessWidth::HalfWord,
                    _ => AccessWidth::Word,
                },
            });
        }
        if let Some(value) = self.bus.read_memory_fast(a, size) {
            if !self.fetching
                && (a & !0x08000000) < crate::memory_map::FLASH_SIZE as u32
                && self.bus.programmer.data_blocked((a & !0x08000000) as usize)
            {
                self.touched_mmio = true;
                return Ok(0);
            }
            return Ok(value);
        }
        self.read_peripheral(a, size)
    }

    // Keep the peripheral decoder out of instruction fetches and SRAM loads.
    #[inline(never)]
    fn read_peripheral(&mut self, a: u32, size: usize) -> Result<u32, BusError> {
        self.touched_mmio |= a >= 0x4000_0000;
        if (0x4000_0000..0xe000_0000).contains(&a) {
            self.bus.set_tick(Tick(self.now));
        }
        if let Some(store) = self.lenient_mmio.as_deref_mut()
            && crate::lenient_policy::Stm32Policy.claims(a)
        {
            let read = |store: &mut LenientMmio| {
                crate::lenient_policy::Stm32Policy.read(store, a, size as u8, self.now, self.pc)
            };
            return (if self.suppress_warnings {
                store.without_warning_records(read)
            } else {
                read(store)
            })
            .ok_or(BusError::Unmapped { address: a });
        }
        if a >= 0xe000_0000 {
            // A batch services SysTick only at its boundaries; PPB accesses must
            // observe it at the access tick exactly as step_one does.
            self.scs.advance(self.now);
            if size != 4 || a & 3 != 0 {
                return Err(BusError::Alignment {
                    address: a,
                    width: if size == 1 {
                        AccessWidth::Byte
                    } else if size == 2 {
                        AccessWidth::HalfWord
                    } else {
                        AccessWidth::Word
                    },
                });
            }
            return self
                .scs
                .read_with_ipsr(a, self.now, self.ipsr)
                .or_else(|| ppb_fallback(self.scs, a))
                .ok_or(BusError::Unmapped { address: a });
        }
        match size {
            1 => self.bus.read8(&(), a).map(u32::from),
            2 => self.bus.read16(&(), a).map(u32::from),
            _ => self.bus.read32(&(), a),
        }
    }
    fn write(&mut self, a: u32, size: usize, v: u32) -> Result<(), BusError> {
        if a & (size as u32 - 1) != 0 {
            return Err(BusError::Alignment {
                address: a,
                width: match size {
                    1 => AccessWidth::Byte,
                    2 => AccessWidth::HalfWord,
                    _ => AccessWidth::Word,
                },
            });
        }
        if self.bus.write_sram_fast(a, size, v) {
            self.code_write = true;
            return Ok(());
        }
        // Array stores start a new deadline and close the outstanding batch.
        if a & !0x0800_0000 < crate::memory_map::FLASH_SIZE as u32 {
            self.touched_mmio = true;
            self.bus.set_tick(Tick(self.now));
        }
        self.touched_mmio |= a >= 0x4000_0000;
        if (0x4000_0000..0xe000_0000).contains(&a) {
            self.bus.set_tick(Tick(self.now));
        }
        if let Some(store) = self.lenient_mmio.as_deref_mut()
            && crate::lenient_policy::Stm32Policy.claims(a)
        {
            let write = |store: &mut LenientMmio| {
                crate::lenient_policy::Stm32Policy.write(store, a, size as u8, v, self.now, self.pc)
            };
            if if self.suppress_warnings {
                store.without_warning_records(write)
            } else {
                write(store)
            } {
                return Ok(());
            }
        }
        if a >= 0xe000_0000 {
            // A batch services SysTick only at its boundaries; PPB accesses must
            // observe it at the access tick exactly as step_one does.
            self.scs.advance(self.now);
            if size != 4 || a & 3 != 0 {
                return Err(BusError::Alignment {
                    address: a,
                    width: if size == 1 {
                        AccessWidth::Byte
                    } else if size == 2 {
                        AccessWidth::HalfWord
                    } else {
                        AccessWidth::Word
                    },
                });
            }
            if self.scs.write(a, v, self.now) {
                if a == 0xe000_ed10 && v & 0x02 != 0 {
                    self.unsupported_scs = Some("SCB SCR.SLEEPONEXIT");
                }
                return Ok(());
            }
            return match self.scs.write_mpu(a, v) {
                Ok(true) => Ok(()),
                Ok(false) => Err(BusError::Unmapped { address: a }),
                Err(message) => {
                    self.mpu_error = Some(message);
                    Err(BusError::AccessViolation { address: a })
                }
            };
        }
        let result = match size {
            1 => self.bus.write8(&(), a, v as u8),
            2 => self.bus.write16(&(), a, v as u16),
            _ => self.bus.write32(&(), a, v),
        };
        if result.is_ok()
            && (crate::memory_map::SRAM_BASE
                ..crate::memory_map::SRAM_BASE + crate::memory_map::SRAM_SIZE as u32)
                .contains(&a)
        {
            self.code_write = true;
        }
        result
    }
}
impl BusAccessor<()> for CpuBus<'_> {
    fn read8(&mut self, _: &(), a: u32) -> Result<u8, BusError> {
        self.read(a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        self.read(a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        self.read(a, 4)
    }
    fn write8(&mut self, _: &(), a: u32, v: u8) -> Result<(), BusError> {
        self.write(a, 1, v as u32)
    }
    fn write16(&mut self, _: &(), a: u32, v: u16) -> Result<(), BusError> {
        self.write(a, 2, v as u32)
    }
    fn write32(&mut self, _: &(), a: u32, v: u32) -> Result<(), BusError> {
        self.write(a, 4, v)
    }
    fn probe(&self, _: &(), a: u32, w: AccessWidth, k: BusAccessKind) -> Result<(), BusError> {
        if a >= 0xe000_0000 {
            Ok(())
        } else {
            self.bus.probe(&(), a, w, k)
        }
    }
}

impl BusAccessor<()> for &mut CpuBus<'_> {
    fn read8(&mut self, ctx: &(), a: u32) -> Result<u8, BusError> {
        (**self).read8(ctx, a)
    }
    fn read16(&mut self, ctx: &(), a: u32) -> Result<u16, BusError> {
        (**self).read16(ctx, a)
    }
    fn read32(&mut self, ctx: &(), a: u32) -> Result<u32, BusError> {
        (**self).read32(ctx, a)
    }
    fn write8(&mut self, ctx: &(), a: u32, v: u8) -> Result<(), BusError> {
        (**self).write8(ctx, a, v)
    }
    fn write16(&mut self, ctx: &(), a: u32, v: u16) -> Result<(), BusError> {
        (**self).write16(ctx, a, v)
    }
    fn write32(&mut self, ctx: &(), a: u32, v: u32) -> Result<(), BusError> {
        (**self).write32(ctx, a, v)
    }
    fn probe(&self, ctx: &(), a: u32, w: AccessWidth, k: BusAccessKind) -> Result<(), BusError> {
        (**self).probe(ctx, a, w, k)
    }
}

impl ProtectedPort<(), 8> for &mut CpuBus<'_> {
    fn mpu(&self) -> &Pmsa<8> {
        self.scs.mpu()
    }
}

#[inline(never)]
fn checked_step(
    cpu: &mut CpuState<CortexM0Plus>,
    cache: &mut DecodeCache,
    bus: &mut CpuBus<'_>,
) -> Result<(), CpuError> {
    let negative = bus.scs.negative_priority();
    let mut bus = ProtectedBus::new(bus, cpu, negative);
    bus.inner_mut().fetching = true;
    let (insn, width, _) = bus.fetch_batch(cache, cpu.pc, &())?;
    bus.inner_mut().fetching = false;
    execute_checked(cpu, &mut bus, &(), insn, width)
}

pub struct Stm32g071System {
    cpu: CpuState<CortexM0Plus>,
    bus: Stm32g071Bus,
    scs: Scs<32, Pmsa<8>>,
    tick: Tick,
    executed: u64,
    last_instruction_ok: bool,
    halt: Option<String>,
    hse_hz: Option<u32>,
    fault_policy: FaultPolicy,
    lenient_mmio: Option<Box<LenientMmio>>,
    sleeping: Option<SleepKind>,
    event: bool,
    observed_nvic_pending: u32,
    observed_scb_pending: u32,
    debug: mimop::debug::DebugState,
    cache: DecodeCache,
    cache_epoch: u64,
    batched_ticks: u64,
    sleep_ff_ticks: u64,
    batch_exits: u64,
    boundary_dirty: bool,
    op_limit_policy: OpLimitPolicy,
    op_limit_warnings: mimop::op_limits::OpLimitRecorder,
}
/// A failed fetch leaves the slot's old instruction in place.
#[cold]
#[inline(never)]
fn fill_decode_entry(
    slot: &mut v6m::decode_cache::Slot<'_>,
    cpu: &CpuState<CortexM0Plus>,
    bus: &mut CpuBus<'_>,
) -> Result<(), v6m::execute::CpuError> {
    bus.fetching = true;
    let result = v6m::execute::fetch_decode(cpu, bus, &());
    bus.fetching = false;
    let (insn, width) = result?;
    slot.fill(insn, width);
    Ok(())
}

impl Stm32g071System {
    // G071 applies the limit policy first so a bus halt takes precedence.
    #[cold]
    fn service_bus_attention(&mut self) {
        if self.bus.has_op_limits() {
            let violations = self.bus.take_op_limits();
            self.op_limit_warnings.apply(
                self.op_limit_policy,
                violations,
                self.tick.0,
                self.cpu.pc,
                &mut self.halt,
            );
        }
        if let Some(s) = self.bus.take_halt_reason() {
            self.halt = Some(s);
        }
    }
    pub fn set_op_limit_policy(&mut self, policy: OpLimitPolicy) {
        self.op_limit_policy = policy;
    }
    pub fn op_limit_policy(&self) -> OpLimitPolicy {
        self.op_limit_policy
    }
    pub fn op_limit_warnings(&self) -> Vec<String> {
        self.op_limit_warnings.warning_lines()
    }
    pub fn to_state(&self) -> Result<crate::state::Stm32g071State, mimop::state::StateError> {
        let mut bus = self.bus.clone();
        bus.canonicalize_state();
        bus.iwdg.sync(self.tick.0);
        bus.wwdg.sync(self.tick.0);
        Ok(crate::state::Stm32g071State {
            cpu: self.cpu.clone(),
            bus,
            scs: self.scs.clone(),
            lenient_mmio: self.lenient_mmio.as_deref().map(LenientMmio::to_state),
            tick: self.tick,
            executed: self.executed,
            halt: self.halt.clone(),
            hse_hz: self.hse_hz,
            fault_policy: self.fault_policy,
            sleeping: self.sleeping,
            event: self.event,
            observed_nvic_pending: self.observed_nvic_pending,
            observed_scb_pending: self.observed_scb_pending,
            op_limit_policy: self.op_limit_policy,
            op_limit_warnings: self.op_limit_warnings.to_state(),
        })
    }
    pub fn from_state(
        state: crate::state::Stm32g071State,
    ) -> Result<Self, mimop::state::StateError> {
        use mimop::state::StateError;
        if (state.bus.stopped && (state.sleeping.is_none() || state.scs.scb.scr() & 4 == 0))
            || !state.scs.systick.valid_saved_state(state.tick.0)
            || state.cpu.ipsr > 47
            || !state.bus.valid_saved_state()
            || state.scs.mpu().validate().is_err()
        {
            return Err(StateError::InvalidState(
                "STM32G071 bus or MPU state".into(),
            ));
        }
        let lenient_mmio = state
            .lenient_mmio
            .map(|value| {
                LenientMmio::from_state(
                    value,
                    crate::lenient_reset_values::RESET_VALUES,
                    crate::lenient_policy::Stm32Policy::decode,
                )
            })
            .transpose()?
            .map(Box::new);
        let mut system = Self::new(state.hse_hz);
        system.cpu = state.cpu;
        system.bus = state.bus;
        system.bus.restore_caches();
        system.scs = state.scs;
        system.lenient_mmio = lenient_mmio;
        system.tick = state.tick;
        system.executed = state.executed;
        system.halt = state.halt;
        system.fault_policy = state.fault_policy;
        system.sleeping = state.sleeping;
        system.event = state.event;
        system.observed_nvic_pending = state.observed_nvic_pending;
        system.observed_scb_pending = state.observed_scb_pending;
        system.op_limit_policy = state.op_limit_policy;
        system.op_limit_warnings =
            mimop::op_limits::OpLimitRecorder::from_state(state.op_limit_warnings);
        system.cache_epoch = system.bus.code_epoch();
        // A snapshot may precede the first pad sample or another unserviced boundary.
        system.boundary_dirty = true;
        Ok(system)
    }
    pub fn fork(&self) -> Result<Self, mimop::state::StateError> {
        Self::from_state(self.to_state()?)
    }
    pub fn inject_reg_xor(
        &mut self,
        core: u8,
        reg: &str,
        xor: u32,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let mask = mimop::fault::register_xor_mask(reg, false)
            .ok_or_else(|| InputError::InvalidArgument(format!("register {reg}")))?;
        if core != 0 || xor == 0 || xor & !mask != 0 {
            return Err(InputError::InvalidArgument(format!(
                "register XOR {reg} on core {core}"
            )));
        }
        match reg {
            "sp" => {
                let value = self.cpu.sp() ^ xor;
                self.cpu.set_sp(value);
            }
            "lr" => self.cpu.lr ^= xor,
            "pc" => self.cpu.pc ^= xor,
            "xpsr" => {
                let value = self.cpu.xpsr() ^ xor;
                self.cpu.restore_xpsr(value);
            }
            _ => {
                let n: usize = reg[1..]
                    .parse()
                    .map_err(|_| InputError::InvalidArgument(format!("register {reg}")))?;
                self.cpu.r[n] ^= xor;
            }
        }
        self.scs.advance(self.tick.0);
        self.boundary_dirty = true;
        Ok(())
    }
    pub fn inject_flash_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let offset = addr
            .checked_sub(u64::from(crate::memory_map::FLASH_BASE))
            .filter(|&o| o < crate::memory_map::FLASH_SIZE as u64 && xor != 0)
            .ok_or_else(|| InputError::InvalidArgument(format!("flash XOR at {addr:#x}")))?;
        let value = self.bus.peek(addr as u32, 1).unwrap() as u8 ^ xor;
        self.bus.load_flash(offset as usize, &[value]);
        self.cache.invalidate_all();
        self.cache_epoch = self.bus.code_epoch();
        self.scs.advance(self.tick.0);
        self.boundary_dirty = true;
        Ok(())
    }
    pub fn inject_sram_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let offset = addr
            .checked_sub(u64::from(crate::memory_map::SRAM_BASE))
            .filter(|&o| o < crate::memory_map::SRAM_SIZE as u64 && xor != 0)
            .ok_or_else(|| InputError::InvalidArgument(format!("SRAM XOR at {addr:#x}")))?;
        let value = self.bus.peek(addr as u32, 1).unwrap() as u8 ^ xor;
        self.bus.load_sram(offset as usize, &[value]);
        self.cache.invalidate_range(addr as u32, addr as u32 + 1);
        self.scs.advance(self.tick.0);
        self.boundary_dirty = true;
        Ok(())
    }
    pub fn new(hse_hz: Option<u32>) -> Self {
        // TENMS assumes reset HSI16/HCLK=16 MHz with the RM0444 HCLK/8 reference.
        Self {
            cpu: CpuState::default(),
            bus: Stm32g071Bus::new(hse_hz),
            scs: Scs::new(8, 19_999),
            tick: Tick(0),
            executed: 0,
            last_instruction_ok: false,
            halt: None,
            hse_hz,
            fault_policy: FaultPolicy::Deliver,
            lenient_mmio: None,
            sleeping: None,
            event: false,
            observed_nvic_pending: 0,
            observed_scb_pending: 0,
            debug: Default::default(),
            cache: DecodeCache::new(),
            cache_epoch: 0,
            batched_ticks: 0,
            sleep_ff_ticks: 0,
            batch_exits: 0,
            boundary_dirty: true,
            op_limit_policy: OpLimitPolicy::default(),
            op_limit_warnings: Default::default(),
        }
    }
    pub fn cpu(&self) -> &CpuState<CortexM0Plus> {
        &self.cpu
    }
    pub fn cpu_mut(&mut self) -> &mut CpuState<CortexM0Plus> {
        self.boundary_dirty = true;
        &mut self.cpu
    }

    /// Instance connection bypasses alternate-function pads. Optional GPIO CS is active low.
    pub fn attach_spi_component(
        &mut self,
        id: SpiId,
        model: SpiComponent,
        cs: Option<(PortId, usize)>,
    ) -> usize {
        self.bus.attach_spi_component(id, model, cs)
    }
    pub fn attach_spi_component_routed(
        &mut self,
        id: crate::spi::SpiId,
        model: crate::spi::SpiComponent,
        cs: Option<crate::gpio::Pad>,
        pads: crate::spi::SpiPads,
    ) -> usize {
        self.bus.attach_spi_component_routed(id, model, cs, pads)
    }
    pub fn attach_i2c_component_routed(
        &mut self,
        id: crate::i2c::I2cId,
        model: crate::i2c::I2cComponent,
        pads: (crate::gpio::Pad, crate::gpio::Pad),
    ) -> usize {
        self.bus.attach_i2c_component_routed(id, model, pads)
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        self.bus.spi_port(id)
    }
    /// Instance connection bypasses SCL and SDA pads.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.bus.attach_i2c_component(id, model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        self.bus.i2c_port(id)
    }
    pub fn bus(&self) -> &Stm32g071Bus {
        &self.bus
    }
    pub fn bus_mut(&mut self) -> &mut Stm32g071Bus {
        self.boundary_dirty = true;
        self.bus.invalidate_event_cache();
        &mut self.bus
    }
    pub fn scs(&self) -> &Scs<32, Pmsa<8>> {
        &self.scs
    }
    pub fn scs_mut(&mut self) -> &mut Scs<32, Pmsa<8>> {
        self.boundary_dirty = true;
        &mut self.scs
    }
    pub fn current_tick(&self) -> Tick {
        self.tick
    }
    pub fn executed_instructions(&self) -> u64 {
        self.executed
    }
    pub fn halt_reason(&self) -> Option<&str> {
        self.halt.as_deref()
    }
    pub fn is_halted(&self) -> bool {
        self.halt.is_some()
    }
    pub fn sys_clk_hz(&self) -> u32 {
        self.bus.hclk_hz()
    }
    pub fn fault_policy(&self) -> FaultPolicy {
        self.fault_policy
    }
    pub fn set_fault_policy(&mut self, p: FaultPolicy) {
        self.fault_policy = p
    }
    pub fn set_mmio_policy(&mut self, policy: MmioPolicy) {
        match policy {
            MmioPolicy::Strict => self.lenient_mmio = None,
            MmioPolicy::Lenient if self.lenient_mmio.is_none() => {
                self.lenient_mmio = Some(Box::new(LenientMmio::with_reset_values(
                    crate::lenient_reset_values::RESET_VALUES,
                )));
            }
            MmioPolicy::Lenient => {}
        }
    }
    pub fn mmio_policy(&self) -> MmioPolicy {
        if self.lenient_mmio.is_some() {
            MmioPolicy::Lenient
        } else {
            MmioPolicy::Strict
        }
    }
    pub fn lenient_mmio_warning_count(&self) -> usize {
        self.lenient_mmio
            .as_deref()
            .map_or(0, |mmio| mmio.warnings().len())
    }

    pub fn lenient_mmio_warnings_from(&self, start: usize) -> Vec<String> {
        self.lenient_mmio.as_deref().map_or_else(Vec::new, |mmio| {
            mmio.warnings()
                .get(start..)
                .unwrap_or_default()
                .iter()
                .map(ToString::to_string)
                .collect()
        })
    }

    pub fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.lenient_mmio
            .as_deref()
            .map_or_else(Vec::new, LenientMmio::warning_lines)
    }
    pub fn cpu_read32(&mut self, address: u32) -> Result<u32, BusError> {
        let mut wrapper = CpuBus {
            bus: &mut self.bus,
            lenient_mmio: self.lenient_mmio.as_deref_mut(),
            scs: &mut self.scs,
            now: self.tick.0,
            pc: self.cpu.pc,
            suppress_warnings: true,
            ipsr: self.cpu.ipsr,
            mpu_error: None,
            unsupported_scs: None,
            fetching: false,
            touched_mmio: false,
            code_write: false,
        };
        wrapper.read32(&(), address)
    }
    pub fn cpu_write32(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        self.cpu_write_sized(address, &value.to_le_bytes())
    }
    fn cpu_write_sized(&mut self, address: u32, data: &[u8]) -> Result<(), BusError> {
        self.boundary_dirty = true;
        let mut wrapper = CpuBus {
            bus: &mut self.bus,
            lenient_mmio: self.lenient_mmio.as_deref_mut(),
            scs: &mut self.scs,
            now: self.tick.0,
            pc: self.cpu.pc,
            suppress_warnings: true,
            ipsr: self.cpu.ipsr,
            mpu_error: None,
            unsupported_scs: None,
            fetching: false,
            touched_mmio: false,
            code_write: false,
        };
        Self::write_bus(&mut wrapper, address, data)
    }
    pub fn load_elf(&mut self, data: &[u8]) -> Result<ElfLoadResult, ElfError> {
        let mut staged = Stm32g071Bus::new(self.hse_hz);
        let loaded = crate::elf::load_elf(&mut staged, data)?;
        staged.inherit_analog(&self.bus);
        self.bus = staged;
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_all();
        }
        self.tick = Tick(0);
        self.executed = 0;
        self.last_instruction_ok = false;
        self.batched_ticks = 0;
        self.sleep_ff_ticks = 0;
        self.batch_exits = 0;
        self.reset().map_err(ElfError::Reset)?;
        Ok(loaded)
    }
    pub fn peek(&self, a: u32, size: usize) -> Option<u32> {
        if a >= 0xe000_0000 {
            if size != 4 || a & 3 != 0 {
                return None;
            }
            self.scs
                .peek_with_ipsr(a, self.tick.0, self.cpu.ipsr)
                .or_else(|| ppb_fallback(&self.scs, a))
        } else {
            self.bus.peek(a, size)
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        let (flash, sram) = self.bus.snapshot_bytes();
        let (dma, dmamux, pin_tx) = self.bus.snapshot_peripherals();
        let usart = std::array::from_fn(|i| {
            std::array::from_fn(|r| self.bus.usart[i].config(r as u32 * 4).unwrap_or(0))
        });
        Snapshot {
            cpu: self.cpu.clone(),
            tick: self.tick.0,
            executed: self.executed,
            halt: self.halt.clone(),
            scs: format!("{:?}", self.scs),
            flash,
            sram,
            rcc: self.bus.rcc.registers(),
            usart,
            dma,
            dmamux,
            adc: self.bus.adc.clone(),
            pin_tx,
            bus_state: self.bus.snapshot_state(),
            sleeping: self.sleeping,
            event: self.event,
            observed_nvic_pending: self.observed_nvic_pending,
            observed_scb_pending: self.observed_scb_pending,
        }
    }
    pub fn reset(&mut self) -> Result<(), String> {
        self.system_reset(mimop_stm32_common::ip::ResetCause::Pin)
    }
    pub fn last_watchdog_reset(&self) -> Option<(&'static str, Tick)> {
        self.bus.last_watchdog_reset
    }
    /// Report a controller-detected error at a main flash byte address.
    pub fn inject_flash_ecc(&mut self, address: u32, double: bool) -> bool {
        let i = address.wrapping_sub(0x08000000) as usize;
        if i >= crate::memory_map::FLASH_SIZE || !self.bus.programmer.report_ecc(i, double) {
            return false;
        }
        self.boundary_dirty = true;
        if double {
            self.bus.update_breaks();
            self.scs.scb.set_pending(Exception::Nmi);
        }
        true
    }
    /// Stop the HSE clock while the clock security system watches it. Without
    /// CSSON and HSERDY the failure is not detected and nothing changes.
    pub fn inject_hse_failure(&mut self) -> bool {
        self.boundary_dirty = true;
        self.bus.fail_hse()
    }
    /// Report a parity error of an SRAM read. Needs RAM_PARITY_CHECK in the
    /// option bytes. The read raises an NMI and a HardFault (RM0444 §2.3).
    pub fn inject_sram_parity_error(&mut self) -> bool {
        if !self.bus.sram_parity_error() {
            return false;
        }
        self.boundary_dirty = true;
        self.scs.scb.set_pending(Exception::Nmi);
        self.scs.scb.set_pending(Exception::HardFault);
        true
    }
    /// Set the VDD that the programmable voltage detector compares. 3300 mV initially.
    pub fn set_vdd_mv(&mut self, mv: u32) {
        self.boundary_dirty = true;
        self.bus.set_vdd_mv(mv);
    }
    pub fn inject_watchdog_reset(&mut self) -> Result<(), String> {
        self.system_reset(mimop_stm32_common::ip::ResetCause::Iwdg)
    }
    fn system_reset(&mut self, cause: mimop_stm32_common::ip::ResetCause) -> Result<(), String> {
        let event = match cause {
            mimop_stm32_common::ip::ResetCause::Iwdg => Some(("IWDG", self.tick)),
            mimop_stm32_common::ip::ResetCause::Wwdg => Some(("WWDG", self.tick)),
            _ => self.bus.last_watchdog_reset,
        };
        self.debug.clear_skip();
        self.bus = self.bus.rebuilt_for_reset(self.hse_hz, self.tick, cause);
        self.bus.last_watchdog_reset = event;
        let optr = self.bus.programmer.options();
        let boot = if optr & (5 << 24) == 1 << 24 && optr & 255 != 0xcc {
            if optr & (1 << 25) != 0 {
                return Err("unsupported FLASH_OPTR system ROM boot".into());
            }
            0x20000000
        } else {
            0
        };
        let sp = self
            .bus
            .read32(&(), boot)
            .map_err(|e| format!("reset SP: {e:?}"))?;
        let pc = self
            .bus
            .read32(&(), boot + 4)
            .map_err(|e| format!("reset PC: {e:?}"))?;
        if pc & 1 == 0 {
            return Err(format!("reset vector {pc:#010x} lacks Thumb bit"));
        }
        self.cpu = CpuState::default();
        self.last_instruction_ok = false;
        self.cpu.sp_main = sp;
        self.cpu.pc = pc & !1;
        self.cpu.epsr_t = true;
        self.scs = Scs::new(8, 19_999);
        self.cache.invalidate_all();
        self.cache_epoch = self.bus.code_epoch();
        self.halt = None;
        self.sleeping = None;
        self.event = false;
        self.observed_nvic_pending = 0;
        self.observed_scb_pending = 0;
        self.boundary_dirty = true;
        self.sample_irqs();
        Ok(())
    }
    fn sample_irqs(&mut self) {
        if self.bus.programmer.irq() && !self.scs.nvic.is_active(3) {
            self.scs.nvic.set_pending(3);
        }
        if std::mem::take(&mut self.bus.programmer.changed) {
            self.cache.invalidate_all();
        }
        let mut levels = self.bus.interrupt_levels();
        while levels != 0 {
            let irq = levels.trailing_zeros() as u8;
            levels &= levels - 1;
            if !self.scs.nvic.is_active(irq) {
                self.scs.nvic.set_pending(irq);
            }
        }
        if (self.bus.adc.irq() || self.bus.comp_irq()) && !self.scs.nvic.is_active(12) {
            self.scs.nvic.set_pending(12);
        }
        if self.bus.pvd_irq() && !self.scs.nvic.is_active(1) {
            self.scs.nvic.set_pending(1);
        }
        // The NMI repeats until firmware clears CSSF (RM0444 §5.2.9).
        if self.bus.clock_failed() && !self.scs.is_active(Exception::Nmi) {
            self.scs.scb.set_pending(Exception::Nmi);
        }
        for (i, line) in self.bus.exti_irq_lines().into_iter().enumerate() {
            let irq = [5, 6, 7][i];
            if line && !self.scs.nvic.is_active(irq) {
                self.scs.nvic.set_pending(irq);
            }
        }
        self.scs.nvic.clear_latch_dropped();
    }
    fn lockup(&mut self, cause: &str) {
        self.bus.core_lockup();
        self.halt = Some(format!("lockup: {cause}"));
    }
    #[cold]
    fn fault(&mut self, cause: String) {
        if self.fault_policy == FaultPolicy::HaltBeforeDelivery {
            self.halt = Some(cause);
            return;
        }
        match fault::escalate_fault(&self.scs) {
            FaultOutcome::PendHardFault => self.scs.scb.set_pending(Exception::HardFault),
            FaultOutcome::Lockup => self.lockup(&cause),
        }
    }
    // Sample once per batch or single step. PPB accesses and CONTROL.nPRIV
    // changes end a batch, and exception entry and return occur at boundaries.
    // Handler mode still needs checked return to an unprivileged Thread.
    fn protected(&self) -> bool {
        self.scs.mpu().enabled() || self.cpu.control & 1 != 0
    }

    #[cold]
    fn invalid_vector(&mut self, record: impl FnOnce(u8, u32)) {
        self.fault("invalid exception vector Thumb state".into());
        if self.halt.is_none() {
            // DDI 0419E: no instruction may execute with T clear. Preserve the
            // intermediate entry before HardFault replaces IPSR and PC.
            record(self.cpu.ipsr, self.cpu.pc);
            fn ignore_entry(_: u8, _: u32) {}
            self.take_pending(ignore_entry);
        }
    }

    fn take_pending(&mut self, invalid: impl FnOnce(u8, u32)) {
        if let Some(e) = self.scs.highest_pending(self.cpu.primask) {
            if self.protected() {
                return self.take_pending_checked(e, invalid);
            }
            let ret = self.cpu.pc;
            let result =
                exception::take_exception(&mut self.cpu, &mut self.bus, &(), &mut self.scs, e, ret);
            if let Err(err) = result {
                self.halt = Some(format!("exception entry {err:?}"));
            } else {
                self.event = true;
            }
            if !self.cpu.epsr_t {
                self.invalid_vector(invalid)
            }
        }
    }
    #[inline(never)]
    fn take_pending_checked(&mut self, e: Exception, invalid: impl FnOnce(u8, u32)) {
        let ret = self.cpu.pc;
        let result = if self.fault_policy == FaultPolicy::HaltBeforeDelivery {
            exception::take_exception_halting_on_stacking_fault(
                &mut self.cpu,
                &mut self.bus,
                &(),
                &mut self.scs,
                e,
                ret,
            )
            .map(|_| ())
        } else {
            exception::take_exception_checked(
                &mut self.cpu,
                &mut self.bus,
                &(),
                &mut self.scs,
                e,
                ret,
            )
            .map(|_| ())
        };
        match result {
            Err(ExceptionError::Stacking(a)) => {
                self.halt = Some(format!(
                    "MPU stacking fault at {a:#010x} PC={ret:#010x}, exception={}, tick={}",
                    e.number(),
                    self.tick.0
                ))
            }
            Err(ExceptionError::Lockup) if self.cpu.epsr_t => self.lockup("stacking fault"),
            Err(ExceptionError::Lockup) | Ok(()) if !self.cpu.epsr_t => {
                self.invalid_vector(invalid)
            }
            Err(err) => self.halt = Some(format!("exception entry {err:?}")),
            Ok(()) => self.event = true,
        }
    }
    #[inline(never)]
    fn return_checked(&mut self) -> bool {
        let pc = self.cpu.pc;
        let result = if self.fault_policy == FaultPolicy::HaltBeforeDelivery {
            exception::return_exception_halting_on_unstacking_fault(
                &mut self.cpu,
                &mut self.bus,
                &(),
                &mut self.scs,
                pc,
            )
        } else {
            exception::return_exception_checked(
                &mut self.cpu,
                &mut self.bus,
                &(),
                &mut self.scs,
                pc,
            )
        };
        match result {
            Ok(ReturnOutcome::NotExceptionReturn) => return false,
            Ok(outcome) => {
                self.event = true;
                return matches!(outcome, ReturnOutcome::TailChained(_));
            }
            Err(ExceptionError::Lockup) => self.lockup("unstacking fault"),
            Err(e) => {
                self.cpu.pc = self.cpu.exc_return_pc;
                if let ExceptionError::Unstacking(a) = e {
                    self.halt = Some(format!(
                        "MPU unstacking fault at {a:#010x} PC={:#010x}, exception={}, tick={}",
                        self.cpu.pc, self.cpu.ipsr, self.tick.0
                    ));
                } else {
                    self.fault(format!("exception return {e:?}"));
                }
            }
        }
        false
    }
    #[cold]
    fn requests(&mut self) -> bool {
        let bits = self.cpu.take_requests();
        let mut tail_chained = false;
        if bits & CpuState::<CortexM0Plus>::EXC_RETURN_REQUEST != 0 {
            if self.protected() {
                tail_chained = self.return_checked();
            } else {
                let pc = self.cpu.pc;
                let result = exception::return_exception(
                    &mut self.cpu,
                    &mut self.bus,
                    &(),
                    &mut self.scs,
                    pc,
                );
                match result {
                    Ok(returned) => self.event |= returned,
                    Err(e) => {
                        self.cpu.pc = self.cpu.exc_return_pc;
                        self.fault(format!("exception return {e:?}"));
                    }
                }
            }
            if !self.cpu.epsr_t && self.halt.is_none() {
                self.fault("INVSTATE on exception return".into());
            }
        }
        if bits & CpuState::<CortexM0Plus>::SVC_REQUEST != 0 {
            match fault::svc_outcome(&self.scs, self.cpu.primask) {
                SvcOutcome::PendSvCall => self.scs.scb.set_pending(Exception::SvCall),
                SvcOutcome::PendHardFault => self.fault("SVC priority".into()),
                SvcOutcome::Lockup => self.lockup("SVC in HardFault or NMI"),
            }
        }
        if bits & CpuState::<CortexM0Plus>::SEV_REQUEST != 0 {
            self.event = true;
        }
        if bits & CpuState::<CortexM0Plus>::WFE_REQUEST != 0 {
            if self.event {
                self.event = false
            } else {
                self.sleeping = Some(SleepKind::Wfe)
            }
        }
        if bits & CpuState::<CortexM0Plus>::WFI_REQUEST != 0 {
            self.sleeping = Some(SleepKind::Wfi)
        }
        tail_chained
    }
    fn service_boundary(&mut self) -> bool {
        self.service_boundary_with(|_, _| {})
    }

    #[inline]
    fn service_boundary_with(&mut self, invalid: impl FnOnce(u8, u32)) -> bool {
        if self.halt.is_some() {
            return false;
        }
        if !self.boundary_dirty
            && self.sleeping.is_none()
            && self.scs.systick.next_fire() > self.tick.0
            && self.bus.next_event().is_none_or(|due| due > self.tick)
            && self.scs.highest_pending(self.cpu.primask).is_none()
        {
            self.bus.set_quiet_tick(self.tick);
            return false;
        }
        self.arbitrate_boundary::<true>(invalid)
    }

    #[inline(never)]
    fn arbitrate_boundary<const DELIVER: bool>(&mut self, invalid: impl FnOnce(u8, u32)) -> bool {
        self.boundary_dirty = false;
        if self.scs.scb.scr() & 0x02 != 0 {
            self.halt = Some("unsupported STM32G071 SCB SCR.SLEEPONEXIT".into());
            return false;
        }
        if self.bus.programmer.launch {
            if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::Options) {
                self.halt = Some(e);
            }
            return true;
        }
        if self.scs.scb.take_sysreset_request() {
            if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::Software) {
                self.halt = Some(e);
            }
            return true;
        }
        if self.bus.stopped {
            let wake = self.bus.advance_stop(self.tick);
            if self.bus.resets() {
                if let Some(cause) = mimop_stm32_common::power::reset(self.bus.iwdg.expired, wake) {
                    if let Err(e) = self.system_reset(cause) {
                        self.halt = Some(e);
                    }
                    return true;
                }
                return false;
            }
        } else {
            self.bus.set_tick(self.tick);
        }
        if self.bus.iwdg.expired {
            if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::Iwdg) {
                self.halt = Some(e);
            }
            return true;
        }
        if self.bus.wwdg.expired {
            if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::Wwdg) {
                self.halt = Some(e);
            }
            return true;
        }
        const WWDG_IRQ: u8 = 0;
        if self.bus.wwdg.irq() && !self.scs.nvic.is_active(WWDG_IRQ) {
            self.scs.nvic.set_pending(WWDG_IRQ);
        }
        self.bus.sample_exti_edges();
        if self.bus.take_exti_event() {
            self.event = true;
        }
        // Advancing early rebases SysTick even when disabled, making saves depend on re-sampling.
        if self.scs.systick.next_fire() <= self.tick.0 {
            self.scs.advance(self.tick.0);
        }
        self.sample_irqs();
        if self.scs.scb.scr() & 0x10 != 0
            && (self.scs.nvic.pending() & !self.observed_nvic_pending != 0
                || self.scs.scb.pending() & !self.observed_scb_pending != 0)
        {
            self.event = true;
        }
        // DDI 0419E B1.5.18–19. Only WFE observes events, and wake preserves the event register.
        let wakes = match self.sleeping {
            Some(SleepKind::Wfe) => {
                self.event || self.scs.highest_pending(self.cpu.primask).is_some()
            }
            Some(SleepKind::Wfi) => self.scs.highest_pending_for_wake().is_some(),
            None => false,
        };
        if wakes {
            self.sleeping = None;
            if self.bus.stopped {
                self.bus.resume_stop();
                self.scs.systick.resume(self.tick.0);
            }
        } else if self.sleeping.is_some() && !self.bus.stopped && self.scs.scb.scr() & 4 != 0 {
            if self.bus.low_power_reset() {
                if let Err(e) = self.system_reset(mimop_stm32_common::ip::ResetCause::LowPower) {
                    self.halt = Some(e);
                }
                return true;
            }
            match self.bus.enter_stop() {
                Ok(()) => self.scs.systick.pause(self.tick.0),
                Err(e) => {
                    self.sleeping = None;
                    self.halt = Some(e);
                    return false;
                }
            }
        }
        if DELIVER && self.sleeping.is_none() {
            self.take_pending(invalid);
        }
        self.observed_nvic_pending = self.scs.nvic.pending();
        self.observed_scb_pending = self.scs.scb.pending();
        false
    }
    #[cold]
    fn halt_mpu(&mut self, message: &str) {
        self.halt = Some(format!(
            "{message} at PC={:#010x}, tick={}",
            self.cpu.pc, self.tick.0
        ));
    }
    #[cold]
    fn halt_scs(&mut self, s: &str) {
        self.halt = Some(format!("unsupported STM32G071 {s}"));
    }
    #[cold]
    fn instruction_fault(&mut self, e: CpuError) {
        let cause = match e {
            CpuError::BusError(
                BusError::AccessViolation { address } | BusError::PrivilegeViolation { address },
            ) => format!("CPU fault {e:?} at {address:#010x}"),
            _ => format!("CPU fault {e:?}"),
        };
        self.fault(cause);
    }
    #[cold]
    fn instruction_error(&mut self, e: CpuError, mpu_error: Option<&'static str>) {
        if matches!(e, CpuError::Breakpoint { .. }) && self.debug.trap() {
            return;
        }
        // A rejected MPU write stops the emulator under every fault policy.
        match mpu_error {
            Some(message) => self.halt_mpu(message),
            None => self.instruction_fault(e),
        }
    }
    fn finish_instruction(
        &mut self,
        result: Result<(), CpuError>,
        mpu_error: Option<&'static str>,
        unsupported_scs: Option<&'static str>,
        requested: bool,
    ) -> bool {
        if let Some(s) = unsupported_scs {
            self.halt_scs(s);
        }
        let tail_chained = requested && self.requests();
        if let Err(e) = result {
            self.instruction_error(e, mpu_error);
        }
        if self.bus.attention_pending() {
            self.service_bus_attention();
        }
        tail_chained
    }
    fn execute_cached(&mut self) -> bool {
        if self.cache_epoch != self.bus.code_epoch() {
            self.cache.invalidate_all();
            self.cache_epoch = self.bus.code_epoch();
        }
        if let Some((start, end)) = self.bus.take_sram_writes() {
            self.cache.invalidate_range(start, end);
        }
        let protected = self.protected();
        let before_mask = self.cpu.primask;
        let pc = self.cpu.pc;
        let mut wrapper = CpuBus {
            bus: &mut self.bus,
            lenient_mmio: self.lenient_mmio.as_deref_mut(),
            scs: &mut self.scs,
            now: self.tick.0,
            pc,
            suppress_warnings: false,
            ipsr: self.cpu.ipsr,
            mpu_error: None,
            unsupported_scs: None,
            fetching: false,
            touched_mmio: false,
            code_write: false,
        };
        let result = if protected {
            checked_step(&mut self.cpu, &mut self.cache, &mut wrapper)
        } else {
            let mut slot = self.cache.slot(pc);
            if !slot.hit()
                && let Err(e) = fill_decode_entry(&mut slot, &self.cpu, &mut wrapper)
            {
                Err(e)
            } else {
                let (insn, width, _) = slot.decoded();
                v6m::execute::execute_decoded(&mut self.cpu, &mut wrapper, &(), insn, width)
            }
        };
        let touched = wrapper.touched_mmio;
        let mpu_error = wrapper.mpu_error;
        let unsupported_scs = wrapper.unsupported_scs;
        self.last_instruction_ok = result.is_ok();
        self.executed += 1;
        let requested = self.cpu.has_requests();
        self.boundary_dirty |= touched || requested || before_mask != self.cpu.primask;
        let tail_chained = self.finish_instruction(result, mpu_error, unsupported_scs, requested);
        self.tick.0 += 1;
        tail_chained
    }
    fn execute_batch<const CHECKED: bool>(&mut self, end: u64) {
        if self.cache_epoch != self.bus.code_epoch() {
            self.cache.invalidate_all();
            self.cache_epoch = self.bus.code_epoch();
        }
        if let Some((start, end)) = self.bus.take_sram_writes() {
            self.cache.invalidate_range(start, end);
        }
        let mut wrapper = CpuBus {
            bus: &mut self.bus,
            lenient_mmio: self.lenient_mmio.as_deref_mut(),
            scs: &mut self.scs,
            now: self.tick.0,
            pc: self.cpu.pc,
            suppress_warnings: false,
            ipsr: self.cpu.ipsr,
            mpu_error: None,
            unsupported_scs: None,
            fetching: false,
            touched_mmio: false,
            code_write: false,
        };
        let mut now = self.tick.0;
        let mut exit_result = None;
        if CHECKED {
            let negative = wrapper.scs.negative_priority();
            let mut bus = ProtectedBus::new(&mut wrapper, &self.cpu, negative);
            while now < end {
                let pc = self.cpu.pc;
                let before_mask = self.cpu.primask;
                bus.inner_mut().now = now;
                bus.inner_mut().pc = pc;
                #[cfg(debug_assertions)]
                {
                    let negative = bus.inner_mut().scs.negative_priority();
                    bus.assert_context(&self.cpu, negative);
                }
                bus.inner_mut().fetching = true;
                let (insn, width, full) = match bus.fetch_batch(&mut self.cache, pc, &()) {
                    Ok(decoded) => decoded,
                    Err(e) => {
                        exit_result = Some(Err(e));
                        break;
                    }
                };
                bus.inner_mut().fetching = false;
                // Not execute_checked: sharing its body with checked_step makes the
                // interpreter a call per instruction (DESIGN.md §10.15).
                let rollback = v6m::protection::TransferRollback::new(&self.cpu, insn);
                let result =
                    v6m::execute::execute_decoded(&mut self.cpu, &mut bus, &(), insn, width);
                if let Err(e) = &result {
                    rollback.on_error(&mut self.cpu, e);
                }
                debug_assert!(full || result.is_ok() && !bus.inner_mut().code_write);
                if full
                    && bus
                        .inner_mut()
                        .ends_batch(&mut self.cache, &self.cpu, before_mask, &result)
                {
                    exit_result = Some(result);
                    break;
                }
                now += 1;
            }
        } else {
            while now < end {
                let pc = self.cpu.pc;
                let before_mask = self.cpu.primask;
                wrapper.now = now;
                wrapper.pc = pc;
                let mut slot = self.cache.slot(pc);
                if !slot.hit()
                    && let Err(e) = fill_decode_entry(&mut slot, &self.cpu, &mut wrapper)
                {
                    exit_result = Some(Err(e));
                    break;
                }
                let (insn, width, full) = slot.decoded();
                let result =
                    v6m::execute::execute_decoded(&mut self.cpu, &mut wrapper, &(), insn, width);
                debug_assert!(full || result.is_ok() && !wrapper.code_write);
                if full && wrapper.ends_batch(&mut self.cache, &self.cpu, before_mask, &result) {
                    exit_result = Some(result);
                    break;
                }
                now += 1;
            }
        }
        self.tick.0 = now;
        let mpu_error = wrapper.mpu_error;
        let unsupported_scs = wrapper.unsupported_scs;
        if let Some(result) = exit_result {
            // A halt skips the closing boundary, so the bus must already be at
            // the tick where a single step leaves it.
            self.bus.set_quiet_tick(self.tick);
            self.finish_instruction(result, mpu_error, unsupported_scs, self.cpu.has_requests());
            self.boundary_dirty = true;
            self.tick.0 += 1;
        }
    }
    fn flash_wait(&self) -> bool {
        self.bus.programmer.deadline().is_some() && self.probe_flash_read()
    }
    #[inline(never)]
    fn probe_flash_read(&self) -> bool {
        let mut probe = mimop_stm32_common::flash_wait::ReadProbe::new(|a, n| {
            if self.bus.programmer.waits(a, crate::memory_map::FLASH_SIZE) {
                None
            } else {
                Some(self.peek(a, n).unwrap_or(0))
            }
        });
        let _ = mimop_cortex_m::v6m::execute::execute_one(&mut self.cpu.clone(), &mut probe, &());
        probe.blocked
    }

    pub fn step_one(&mut self) -> bool {
        if self.service_boundary() {
            return self.halt.is_none();
        }
        self.after_boundary::<false>()
    }
    #[inline(always)]
    fn after_boundary<const DEBUG: bool>(&mut self) -> bool {
        if self.halt.is_some() {
            return false;
        }
        if self.sleeping.is_some() || self.flash_wait() {
            self.tick.0 += 1;
        } else {
            self.execute_cached();
            if DEBUG && self.debug.trapped() {
                // A trapped BKPT does not retire.
                self.tick.0 -= 1;
                self.executed -= 1;
                return false;
            }
        }
        self.service_boundary();
        self.halt.is_none()
    }
    fn observed_boundary<O: mimop::exec_observe::ExecObserver + ?Sized>(
        &mut self,
        obs: &mut O,
    ) -> bool {
        let tick = self.tick.0;
        let mut pc = self.cpu.pc;
        let ipsr = self.cpu.ipsr;
        let reset = self.service_boundary_with(|first, handler| {
            obs.exception_entry(0, first.into(), pc, handler, tick);
            pc = handler;
        });
        if reset {
            if self.halt.is_none() {
                obs.core_reset(0, self.cpu.pc, tick);
            }
        } else if self.cpu.ipsr != ipsr {
            obs.exception_entry(0, self.cpu.ipsr.into(), pc, self.cpu.pc, tick);
        }
        reset
    }

    /// Execute one architectural step with instruction and exception observation.
    pub fn step_one_observed<O: mimop::exec_observe::ExecObserver + ?Sized>(
        &mut self,
        obs: &mut O,
    ) -> bool {
        let tick = self.tick.0;
        if self.observed_boundary(obs) {
            return self.halt.is_none();
        }
        if self.halt.is_some() {
            return false;
        }
        if self.sleeping.is_some() || self.flash_wait() {
            self.tick.0 += 1;
        } else {
            let pc = self.cpu.pc;
            let ipsr = self.cpu.ipsr;
            let executed = self.executed;
            let tail_chained = self.execute_cached();
            if self.executed != executed && self.last_instruction_ok && self.halt.is_none() {
                obs.retired(0, pc, tick, 1);
            }
            if tail_chained {
                obs.exception_entry(
                    0,
                    self.cpu.ipsr.into(),
                    self.cpu.exc_return_pc,
                    self.cpu.pc,
                    self.tick.0,
                );
            } else if ipsr != 0 && self.cpu.ipsr != ipsr {
                obs.exception_return(0, self.cpu.pc, self.tick.0);
            }
        }
        self.observed_boundary(obs);
        self.halt.is_none()
    }
    /// Host input must be arbitrated before the CLI can skip an idle interval.
    pub fn deep_sleep_deadline(&self) -> Option<u64> {
        (self.bus.stopped && !self.boundary_dirty)
            .then(|| self.bus.next_event().map_or(u64::MAX, |t| t.0))
    }
    pub fn run_until(&mut self, limit: Tick) {
        if self.debug.halted() {
            while self.tick < limit && self.halt.is_none() {
                self.bus.debug_watchdogs(self.tick, true);
                let end = self.bus.next_event().unwrap_or(limit).min(limit);
                self.tick = end;
                self.arbitrate_boundary::<false>(|_, _| {});
            }
            // Resume and single-step must arbitrate before executing the next instruction.
            self.boundary_dirty = true;
            self.bus.debug_watchdogs(self.tick, false);
            return;
        }

        self.run_until_mode::<false>(limit);
    }
    fn run_until_mode<const DEBUG: bool>(&mut self, limit: Tick) {
        self.run_until_impl::<false, DEBUG>(limit);
    }

    pub fn run_until_clock_change(&mut self, limit: Tick) {
        self.run_until_impl::<true, false>(limit);
    }

    fn run_until_impl<const WATCH_CLOCK: bool, const DEBUG: bool>(&mut self, limit: Tick) {
        let hz = if WATCH_CLOCK { self.sys_clk_hz() } else { 0 };
        if self.tick >= limit || self.halt.is_some() {
            return;
        }
        self.service_boundary();
        while self.tick < limit && self.halt.is_none() && (!WATCH_CLOCK || self.sys_clk_hz() == hz)
        {
            let end = limit
                .0
                .min(self.bus.next_event().map_or(u64::MAX, |t| t.0))
                .min(self.scs.systick.next_fire())
                .max(self.tick.0 + 1);
            if self.sleeping.is_some() || self.flash_wait() {
                let before = self.tick.0;
                self.tick.0 = end;
                self.sleep_ff_ticks += end - before;
                self.service_boundary();
                continue;
            }
            let end = if self.bus.programmer.deadline().is_some() {
                self.tick.0 + 1
            } else {
                end
            };
            let before = self.tick.0;
            if self.protected() {
                self.execute_batch::<true>(end);
            } else {
                self.execute_batch::<false>(end);
            }
            let trapped = DEBUG && self.debug.trapped();
            if trapped {
                self.tick.0 -= 1;
            }
            // One instruction is one tick.
            let ticks = self.tick.0 - before;
            self.batched_ticks += ticks;
            self.executed += ticks;
            self.batch_exits += 1;
            if trapped {
                break;
            }
            self.service_boundary();
        }
    }
    pub fn batched_ticks(&self) -> u64 {
        self.batched_ticks
    }
    pub fn sleep_ff_ticks(&self) -> u64 {
        self.sleep_ff_ticks
    }
    pub fn batch_exits(&self) -> u64 {
        self.batch_exits
    }
    pub fn inject_rx_on_pin(&mut self, port: crate::gpio::PortId, pin: usize, data: u16) -> bool {
        self.boundary_dirty = true;
        self.bus.inject_rx_on_pin(port, pin, data, self.tick)
    }
    pub fn push_rx_on_pin(
        &mut self,
        port: crate::gpio::PortId,
        pin: usize,
        data: u16,
        at: Tick,
    ) -> bool {
        self.boundary_dirty = true;
        self.bus.push_rx_on_pin(port, pin, data, at)
    }
    pub fn push_rx_error_on_pin(
        &mut self,
        port: crate::gpio::PortId,
        pin: usize,
        data: u16,
        error: mimop::fault::UartLineError,
        at: Tick,
    ) -> bool {
        self.boundary_dirty = true;
        self.bus.push_rx_error_on_pin(port, pin, data, error, at)
    }
}

pub use mimop_stm32_common::bmp;
mimop_stm32_common::impl_bmp_machine! { [] Stm32g071System,0,0x460,
 fn mapped(&mut self,_ap:u8,a:u32)->Option<u32>{bmp::component(Self::CORE,a).or_else(||self.peek(a,4).or_else(||self.cpu_read32(a).ok()))}
 fn run(&mut self,end:mimop::time::Tick){self.run_until(end)}
}

#[cfg(test)]
mod boundary;
