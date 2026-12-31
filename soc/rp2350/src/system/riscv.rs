//! Direct ELF startup and reference execution for the RP2350 Hazard3.
mod bus;
use super::*;
use bus::HartBus;
pub(super) use bus::permission_register;
use mimop_riscv::DecodeCache;
use mimop_riscv::hazard3::{Hart, Hazard3Config, Priv, SleepMode, StepOutcome};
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
        e_machine => Err(ElfError::UnsupportedMachine { e_machine }),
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
        });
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

    fn run_registers(&mut self, end: Tick) {
        let budget = end.0 - self.current_tick.0;
        let mut effects = BusEffects::default();
        let (h, mut bus) = self.hart_bus(0, &mut effects);
        let ticks = CACHE.with_borrow_mut(|cache| h.run_registers(&mut bus, cache, budget));
        self.current_tick.0 += ticks;
        self.periph.sio.interrupts.advance(self.current_tick.0);
        self.batched_ticks += ticks;
        self.profile.add_total_steps(ticks);
        self.profile.add_cpu_steps(ticks);
        self.profile.add_timer_settles(ticks);
        self.profile.add_irq_checks(ticks);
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
        if pc < 0x8000
            && outcome == StepOutcome::Retired
            && let Err(reason) = bootrom::hazard3::dispatch(h, pc, &mut bus)
        {
            return self.halt_riscv(id, pc, reason);
        }
        let dirty = bus.inner.effects.gpio_dirty;
        if let Some((addr, reason)) = bus.unsupported.get() {
            return self.halt_riscv(id, pc, format_args!("unsupported {reason} at {addr:#010x}"));
        }
        if let StepOutcome::UnsupportedTriggerCsr { addr } = outcome {
            return self.halt_riscv(id, pc, format_args!("unsupported trigger CSR {addr:#x}"));
        }
        // Direct ELF startup provides no ROM handler. Other vectors must
        // pass the same PMP and ACCESSCTRL checks as the next M-mode fetch.
        bus.fetch = h.privilege();
        if let StepOutcome::Trap { mcause } = outcome
            && (h.pc() == h.config().mtvec_reset || h.fetch_instruction(&mut bus, &()).is_none())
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
        let unblock = h.take_unblock_out();
        self.gpio_dirty = dirty;
        if outcome == StepOutcome::Retired {
            self.profile.inc_cpu_steps();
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
        if h.csr_read_debug(0x344).unwrap() & h.csr_read_debug(0x304).unwrap() != 0 {
            self.wfi_sleeping[id as usize] = false;
            self.wfe_sleeping[id as usize] = false;
        }
    }

    pub(super) fn run_hazard3(&mut self, limit: Tick) {
        while self.current_tick < limit && !self.halted {
            if self.is_dormant() && self.wait_dormant(limit) {
                continue;
            }
            let CpuCore::RiscV(h) = &self.core0 else {
                unreachable!()
            };
            let pc = h.pc();
            // Sample host changes and reset edges before trusting deadlines.
            if !self.step_one()
                || self.current_tick >= limit
                || self.is_dormant()
                || self.periph.apb_active
                || self.periph.irq_poll <= self.current_tick.0
                || self.core1_running && matches!(self.core1, CpuCore::Arm(_))
            {
                continue;
            }
            let Some((end, false, false, false)) = self.quiet_window::<false>(limit) else {
                continue;
            };
            self.batch_windows += 1;
            if self.is_asleep(0) && (!self.core1_running || self.is_asleep(1)) {
                self.skip_sleep(end, self.core1_running);
                self.periph.sio.interrupts.advance(end.0);
                continue;
            }
            if self.batch_break && !self.core1_running && self.try_xosc_poll(pc, end) {
                continue;
            }
            while self.current_tick < end {
                let dual = self.core1_running;
                if !dual && !self.is_asleep(0) {
                    self.run_registers(end);
                    if self.current_tick == end {
                        break;
                    }
                }
                let CpuCore::RiscV(h) = &self.core0 else {
                    unreachable!()
                };
                let before = h.pc();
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
                    if self.finish_tick() && !dual && !self.core1_running && stop {
                        self.try_xosc_poll(before, end);
                    }
                    break;
                }
                self.current_tick.0 += 1;
                self.batched_ticks += 1;
                self.count_quiet_tick_probes(dual);
                self.periph.sio.interrupts.advance(self.current_tick.0);
            }
        }
    }

    fn try_xosc_poll(&mut self, pc: u32, end: Tick) -> bool {
        let Some(stable) = self.periph.sysctrl.xosc.stable_at() else {
            return false;
        };
        let bound = end.0.min(stable);
        if bound <= self.current_tick.0 + 3 {
            return false;
        }
        let CpuCore::RiscV(h) = &self.core0 else {
            unreachable!()
        };
        let flash = self.bus.xip();
        let (Some(load), Some(branch)) = (flash.read32(pc), flash.read32(h.pc())) else {
            return false;
        };
        if h.poll_address(pc, load, branch) != Some(0x4004_8004) {
            return false;
        }
        // Execute one complete iteration with normal access and interrupt checks.
        if !self.step_one() || self.batch_break {
            return true;
        }
        let CpuCore::RiscV(h) = &mut self.core0 else {
            unreachable!()
        };
        if h.pc() != pc {
            return true;
        }
        let ticks = (bound - self.current_tick.0) & !1;
        h.retire_repeated(ticks);
        self.current_tick.0 += ticks;
        self.periph.sio.interrupts.advance(self.current_tick.0);
        self.batched_ticks += ticks;
        self.profile.add_total_steps(ticks);
        self.profile.add_cpu_steps(ticks);
        self.profile.add_timer_settles(ticks);
        self.profile.add_irq_checks(ticks);
        true
    }
}
