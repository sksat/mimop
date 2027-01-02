//! Direct ELF startup and reference execution for the RP2350 Hazard3.
mod bus;
use super::*;
use bus::HartBus;
pub(super) use bus::{always_secure, permission_register};
use mimop_riscv::DecodeCache;
use mimop_riscv::hazard3::{Hart, Hazard3Config, PollRead, Priv, SleepMode, StepOutcome};
use object::LittleEndian;
use object::read::elf::FileHeader;
use std::cell::RefCell;

// Decoding is a pure function of freshly fetched bytes, shared across harts.
thread_local! {
    static CACHE: RefCell<DecodeCache> = RefCell::new(DecodeCache::new());
}

fn config(id: u32, errata: &crate::errata::ErrataSet) -> Hazard3Config {
    Hazard3Config {
        // ROM entry (§5.4) and MTVEC.BASE = 0x1fff (table 394).
        reset_vector: 0x7dfc,
        mtvec_reset: 0x7ffc,
        ..crate::errata::hazard3_config(id, errata)
    }
}

pub(super) fn core(id: u32, errata: &crate::errata::ErrataSet) -> CpuCore {
    CpuCore::RiscV(Box::new(Hart::new(config(id, errata))))
}

pub(super) fn valid_core(cpu: &CpuCore, id: u32, errata: &crate::errata::ErrataSet) -> bool {
    match cpu {
        CpuCore::Arm(_) => true,
        CpuCore::RiscV(h) => h.config() == &config(id, errata),
    }
}

pub(super) fn machine(data: &[u8]) -> Result<Arch, ElfError> {
    let header = object::elf::FileHeader32::<LittleEndian>::parse(data)
        .map_err(|e| ElfError::ParseError(e.to_string()))?;
    match header.e_machine(LittleEndian) {
        object::elf::EM_ARM => Ok(Arch::Arm),
        object::elf::EM_RISCV => Ok(Arch::RiscV),
        other => Err(ElfError::UnsupportedMachine { e_machine: other.0 }),
    }
}

impl Rp2350System {
    pub(super) fn load_riscv(&mut self, data: &[u8]) -> Result<ElfLoadResult, ElfError> {
        let mut result = mimop_rp_common::elf::load_riscv_segments(&mut self.bus, data)?;
        let base = result.entry_point;
        // §5.9.3.3–4 and §5.9.5: no vector table. Without ENTRY_POINT the
        // image starts at its lowest address and software initializes x2.
        if let Some((pc, sp)) = image_def::riscv_entry(
            data,
            base,
            self.bus.xip().size().max(self.bus.sram().size()),
        ) {
            result.entry_point = pc;
            result.initial_sp = sp;
        }
        if result.entry_point & 1 != 0 {
            return Err(ElfError::ParseError("odd RISC-V entry point".into()));
        }
        let mut hart = Hart::new(config(0, &self.errata));
        hart.set_pc(result.entry_point);
        hart.set_reg(2, result.initial_sp);
        self.core0 = CpuCore::RiscV(Box::new(hart));
        self.core1 = core(1, &self.errata);
        self.core1_running = false;
        self.boot_target = Some(image_def::BootTarget {
            pc: result.entry_point,
            sp: result.initial_sp,
            vtor: 0,
            msplim: None,
            arch: Arch::RiscV,
        });
        self.periph.sysctrl.rom.otp.start_as(3);
        self.image_loaded = true;
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_all();
        }
        Ok(result)
    }

    #[cold]
    pub(super) fn halt_riscv(&mut self, id: u32, pc: u32, reason: impl std::fmt::Display) -> bool {
        self.halted = true;
        self.halt_reason = Some(format!("RISC-V core{id} pc={pc:#010x}: {reason}"));
        false
    }

    #[inline]
    fn hart_bus<'a>(
        &'a mut self,
        id: u32,
        effects: &'a mut BusEffects,
    ) -> (&'a mut Hart, HartBus<'a>) {
        let (core, nvic, scs) = if id == 0 {
            (&mut self.core0, &mut self.nvic0, &mut self.scs0)
        } else {
            (&mut self.core1, &mut self.nvic1, &mut self.scs1)
        };
        let CpuCore::RiscV(h) = core else {
            unreachable!()
        };

        let bus = HartBus {
            fetch: h.privilege(),
            data: h.data_privilege(),
            unsupported: Default::default(),
            inner: SystemBus {
                bus: &mut self.bus,
                periph: &mut self.periph,
                dma: &mut self.dma,
                monitor: &mut self.global_monitor,
                tick: self.current_tick,
                local: CoreBusBinding {
                    arm_privileged: None,
                    nvic,
                    scs,
                    irq_mask: Default::default(),
                    core_id: id,
                },
                effects,
            },
        };

        (h, bus)
    }

    #[inline(never)]
    pub fn debug_instruction(&mut self, id: u32, raw: u32) -> bool {
        let mut effects = BusEffects::default();
        let (h, mut bus) = self.hart_bus(id, &mut effects);
        let ok = h.debug_instruction(raw, &mut bus) && bus.unsupported.get().is_none();
        self.handle_deferred_side_effects(id, effects.deferred, false);
        self.gpio_dirty |= effects.gpio_dirty;
        ok
    }

    #[inline(never)]
    fn run_single_hart(&mut self, end: Tick) {
        let budget = end.0 - self.current_tick.0;
        let mut effects = BusEffects::default();
        let (h, mut bus) = self.hart_bus(0, &mut effects);
        let start = bus.inner.tick.0;
        let mut previous = None;
        let (ticks, skipped) = CACHE.with_borrow_mut(|cache| {
            h.run_quiet(&mut bus, cache, budget, |bus, addr, pc, x, count| {
                let now = start + count;
                let (value, change) = bus.poll_word(addr, now)?;
                let Some(change) = change else {
                    previous = None;
                    return Some(PollRead::Cycle(value));
                };
                // Between two successive reads the hart executed only register
                // operations. Equal inputs therefore prove a fixed point.
                let mut span = 0;
                if let Some((old_pc, regs, old_value, at)) = previous.take()
                    && pc == old_pc
                    && *x == regs
                    && value == old_value
                    && change > now
                {
                    span = poll_span(now, end.0, change, now - at);
                }
                if span == 0 {
                    previous = Some((pc, *x, value, now));
                    Some(PollRead::Value(value))
                } else {
                    Some(PollRead::Skip(span))
                }
            })
        });
        self.poll_ff_ticks += skipped;
        self.current_tick.0 += ticks;
        self.periph.sio.interrupts.advance(self.current_tick.0);
        self.batched_ticks += ticks;
        account_poll(&mut self.profile, ticks);
    }

    #[inline(never)]
    pub(super) fn step_riscv(&mut self, id: u32) -> bool {
        let mut effects = BusEffects {
            gpio_dirty: self.gpio_dirty,
            ..Default::default()
        };
        let (h, mut bus) = self.hart_bus(id, &mut effects);
        let pc = h.pc();
        let outcome = CACHE.with_borrow_mut(|cache| h.step(&mut bus, &(), cache));
        // Retire the synthetic c.jr ra before applying effects so a trap can preempt the call.
        let rom = bus.inner.periph.sysctrl.rom.rom_boot;
        let mut function = None;
        if !rom && pc < 0x8000 && outcome == StepOutcome::Retired {
            match bootrom::hazard3::dispatch(h, pc, &mut bus) {
                Ok(code) => function = code,
                Err(reason) => return self.halt_riscv(id, pc, reason),
            }
        }
        let dirty = bus.inner.effects.gpio_dirty;
        if let Some((addr, reason)) = bus.unsupported.get() {
            return self.halt_riscv(id, pc, format_args!("unsupported {reason} at {addr:#010x}"));
        }
        if outcome == StepOutcome::UnrecoverablePopret {
            return self.halt_riscv(
                id,
                pc,
                "RP2350-E31: unrecoverable cm.popret bus fault, mepc is unspecified",
            );
        }
        if let StepOutcome::UnsupportedTriggerCsr { addr } = outcome {
            return self.halt_riscv(id, pc, format_args!("unsupported trigger CSR {addr:#x}"));
        }
        // Direct ELF startup provides no ROM handler. Other vectors must
        // pass the same PMP and ACCESSCTRL checks as the next M-mode fetch.
        bus.fetch = h.privilege();
        if let StepOutcome::Trap { mcause } = outcome
            && (!rom && h.pc() == h.config().mtvec_reset
                || h.fetch_instruction(&mut bus, &()).is_none())
        {
            let target = h.pc();
            let cause = match mcause {
                1 => "instruction access fault",
                2 => "illegal instruction",
                3 => "ebreak",
                4 => "load address misaligned",
                5 => "load access fault",
                6 => "Store/AMO address misaligned",
                7 => "Store/AMO access fault",
                8 | 11 => "ecall",
                _ if mcause >> 31 != 0 => "interrupt",
                _ => "unhandled trap",
            };
            return self.halt_riscv(
                id,
                pc,
                format_args!("{cause} mcause={mcause} mtvec target={target:#010x}"),
            );
        }
        let sleep = h.sleep_state().mode;
        let deep = h.sleep_state().deepsleep;
        let unblock = h.take_unblock_out();
        self.gpio_dirty = dirty;
        if outcome == StepOutcome::Retired {
            self.profile.inc_cpu_steps();
        }
        if sleep != SleepMode::Awake && deep {
            self.periph.sysctrl.clocks.set_restart(id as usize, 1);
        }
        match sleep {
            SleepMode::Wfi => self.wfi_sleeping[id as usize] = true,
            SleepMode::Block => self.wfe_sleeping[id as usize] = true,
            SleepMode::Awake => {}
        }
        self.batch_break = effects.mmio_accessed
            || effects.deferred.is_some()
            || effects.fifo_drained
            || outcome != StepOutcome::Retired
            || sleep != SleepMode::Awake;
        if unblock {
            self.batch_break = true;
            self.signal_event(1 - id);
        }
        if effects.deferred.is_some() || effects.fifo_drained {
            self.handle_deferred_side_effects(id, effects.deferred, effects.fifo_drained);
        }
        if let Some(code) = function {
            self.batch_break = true;
            if self.direct_rom_call(id, code).is_none() {
                let name = bootrom::hazard3::name(code).unwrap_or_default();
                return self.halt_riscv(
                    id,
                    pc,
                    format_args!("the boot ROM function {name} needs the ROM image"),
                );
            }
        }
        !self.halted
    }

    #[cold]
    pub(super) fn check_riscv_interrupt(&mut self, id: u32) {
        let lines = self.irq_lines[id as usize];
        let core = if id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        let CpuCore::RiscV(h) = core else {
            unreachable!()
        };
        let sio = &mut self.periph.sio.interrupts;
        sio.advance(self.current_tick.0);
        h.set_soft_irq(sio.soft & (1 << id) != 0);
        h.set_timer_irq(sio.time >= sio.compare[id as usize]);
        let mut changed = h.irq_levels() ^ lines;
        while changed != 0 {
            let n = changed.trailing_zeros();
            h.set_irq(n as usize, lines & (1 << n) != 0);
            changed &= changed - 1;
        }
        if h.irq_wakes() {
            self.wfi_sleeping[id as usize] = false;
            self.wfe_sleeping[id as usize] = false;
        }
    }

    pub(super) fn run_hazard3(&mut self, last: Tick, time: Tick) {
        let mut hz = self.periph.sysctrl.sys_clock.hz();
        let mut limit = self.limit_at(last, time);
        while self.current_tick < limit && !self.halted && matches!(self.core0, CpuCore::RiscV(_)) {
            if self.periph.sysctrl.sys_clock.hz() != hz {
                hz = self.periph.sysctrl.sys_clock.hz();
                limit = self.limit_at(last, time);
                continue;
            }
            if self.is_dormant()
                && (self.wait_dormant(limit) || self.periph.sysctrl.sys_clock.hz() != hz)
            {
                continue;
            }
            // Sample host changes and reset edges before trusting deadlines.
            if !self.step_one()
                || self.current_tick >= limit
                || self.is_dormant()
                || matches!(self.core0, CpuCore::Arm(_))
                || self.core1_running && matches!(self.core1, CpuCore::Arm(_))
            {
                continue;
            }
            if self.periph.sysctrl.clocks.off != 0 && self.gated_activity() {
                self.gated_window::<false>(limit);
                continue;
            }
            if self.periph.apb_active || self.periph.irq_poll <= self.current_tick.0 {
                continue;
            }
            let Some((end, false, false, false)) = self.quiet_window::<false>(limit) else {
                continue;
            };
            self.run_quiet_cores::<false, false>(end, false);
        }
    }

    pub(super) fn run_quiet_cores<const ARM: bool, const GATED: bool>(
        &mut self,
        end: Tick,
        dma: bool,
    ) {
        self.batch_windows += 1;
        if self.is_asleep(0) && (!self.core1_running || self.is_asleep(1)) {
            let elapsed = end.0 - self.current_tick.0;
            self.skip_sleep(end, self.core1_running);
            if GATED {
                self.defer_gates(elapsed);
            }
            if !ARM {
                self.periph.sio.interrupts.advance(end.0);
            }
            return;
        }
        while self.current_tick < end {
            let dual = self.core1_running;
            if !GATED && !dual && !self.is_asleep(0) {
                self.run_single_hart(end);
                if self.current_tick == end {
                    break;
                }
            }
            self.profile.inc_total_steps();
            if !self.step_core::<0>() {
                return;
            }
            let mut stop = self.batch_break;
            if self.core1_running {
                if !self.step_core::<1>() {
                    return;
                }
                stop |= self.batch_break;
            }
            if stop || dual != self.core1_running || self.gpio_dirty {
                self.finish_tick();
                break;
            }
            self.current_tick.0 += 1;
            if GATED && dma && self.dma.has_active_channels() && self.step_inline_dma().escape {
                self.settle_tick();
                break;
            }
            self.batched_ticks += 1;
            self.count_quiet_tick_probes(dual);
            if GATED {
                self.defer_gates(1);
            }
            if !ARM {
                self.periph.sio.interrupts.advance(self.current_tick.0);
            }
        }
    }
}

// RP2350 §§2.1.5, 3.8.2. Store width survives the hart permission checks.
#[test]
fn narrow_hart_store() {
    let mut sys = Rp2350System::new();
    sys.core0 = core(0, &sys.errata);
    let mut effects = BusEffects::default();
    let (_, mut bus) = sys.hart_bus(0, &mut effects);
    let a = 0x400d_800c;
    bus.write8(&(), a + 1, 0x3c).unwrap();
    assert_eq!(bus.read32(&(), a).unwrap(), 0x3c3c_3c3c);
    bus.write16(&(), a + 0x4002, 0xf00d).unwrap();
    assert_eq!(bus.read32(&(), a).unwrap(), 0xf00d_0000);
}

// §10.6.2. User mode is Non-secure, and FORCE_CORE_NS makes core 1 Non-secure.
#[test]
fn non_secure_harts_stay_out_of_secure_blocks() {
    const ACCESSCTRL: u32 = 0x4006_0000;
    const NSP: u32 = 0xacce_00fe;
    let mut sys = Rp2350System::new();
    sys.core0 = core(0, &sys.errata);
    sys.core1 = core(1, &sys.errata);
    let mut effects = BusEffects::default();
    let (_, mut bus) = sys.hart_bus(0, &mut effects);
    for (offset, value) in [(4, 0xacce_0002), (0xa0, NSP)] {
        bus.write32(&(), ACCESSCTRL + offset, value).unwrap();
    }
    for (hart, user) in [(0, false), (0, true), (1, false)] {
        let mut effects = BusEffects::default();
        let (_, mut bus) = sys.hart_bus(hart, &mut effects);
        bus.data = if user { Priv::User } else { Priv::Machine };
        let secure = hart == 0 && !user;
        for address in [0x400e_0000, 0x4015_8000, 0x400b_0024] {
            assert_eq!(bus.read32(&(), address).is_ok(), secure, "{address:#x}");
        }
        // UART0, which NSP opens to privileged code.
        assert_eq!(bus.read32(&(), 0x4007_0018).is_ok(), !user);
        // SPI0
        let write = bus.write32(&(), ACCESSCTRL + 0x90, NSP);
        assert_eq!(write.is_ok(), !user);
        let open = bus.read32(&(), ACCESSCTRL + 0x90).unwrap() == NSP & 0xff;
        assert_eq!(open, secure);
        if secure {
            bus.write32(&(), ACCESSCTRL + 0x90, 0xacce_00fc).unwrap();
        }
    }
}
