//! Direct ELF startup and reference execution for the RP2350 Hazard3.
mod bus;
use super::*;
use bus::HartBus;
use mimop_hazard3::{DecodeCache, Hart, Hazard3Config, Priv, SleepMode, StepOutcome};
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
        self.boot_target = None;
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

    #[inline(never)]
    pub(super) fn step_riscv(&mut self, id: u32) -> bool {
        if id == 1
            && let CpuCore::RiscV(h) = &self.core1
        {
            return self.halt_riscv(id, h.pc(), "core1 execution unsupported");
        }
        let CpuCore::RiscV(h) = &mut self.core0 else {
            unreachable!()
        };
        let pc = h.pc();
        let mut effects = BusEffects {
            gpio_dirty: self.gpio_dirty,
            ..Default::default()
        };
        let mut bus = HartBus {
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
                    nvic: &mut self.nvic0,
                    scs: &mut self.scs0,
                    irq_mask: Default::default(),
                    core_id: id,
                },
                effects: &mut effects,
            },
        };
        let previous = (h.csr_read_debug(0x341), h.csr_read_debug(0x342));
        let outcome = CACHE.with_borrow_mut(|cache| h.step(&mut bus, &(), cache));
        let unsupported = bus.unsupported.get();
        self.gpio_dirty = effects.gpio_dirty;
        if let Some(reason) = unsupported {
            return self.halt_riscv(id, pc, reason);
        }
        if let StepOutcome::Trap { mcause } = outcome {
            let target = h.pc();
            if mcause == 2
                || mcause == 3
                || mcause >> 31 != 0
                || target == pc
                || previous == (Some(pc), Some(mcause))
                || !(self.bus.xip().contains(target) || self.bus.sram().contains(target))
            {
                let cause = match mcause {
                    1 => "instruction access fault",
                    2 => "illegal instruction",
                    3 => "debug breakpoint",
                    5 => "load access fault",
                    7 => "Store/AMO access fault",
                    _ if mcause >> 31 != 0 => "interrupt",
                    _ => "unhandled trap",
                };
                return self.halt_riscv(
                    id,
                    pc,
                    format_args!("{cause} mcause={mcause} mtvec target={target:#010x}"),
                );
            }
        }
        // A default handler can park on a branch to itself. Report the
        // original exception, preserving intentional idle loops elsewhere.
        if outcome == StepOutcome::Retired
            && h.pc() == pc
            && h.csr_read_debug(0x305).unwrap() & !3 == pc
            && let (Some(fault_pc), Some(mcause)) = previous
            && (self.bus.sram().contains(fault_pc) || self.bus.xip().contains(fault_pc))
        {
            return self.halt_riscv(
                id,
                fault_pc,
                format_args!("trap loop mcause={mcause} handler={pc:#010x}"),
            );
        }
        if outcome == StepOutcome::Retired {
            self.profile.inc_cpu_steps();
        }
        match h.sleep_state().mode {
            SleepMode::Wfi => return self.halt_riscv(id, pc, "WFI"),
            SleepMode::Block => return self.halt_riscv(id, pc, "h3.block"),
            SleepMode::Awake => {}
        }
        if h.take_unblock_out() {
            return self.halt_riscv(id, pc, "h3.unblock");
        }
        let mie = h.csr_read_debug(0x304).unwrap();
        if h.csr_read_debug(0x300).unwrap() & 8 != 0 && mie != 0 {
            let reason = if mie & 128 != 0 {
                "MTIME interrupt"
            } else if mie & 8 != 0 {
                "software interrupt"
            } else {
                "external interrupt"
            };
            return self.halt_riscv(id, pc, reason);
        }
        if effects.deferred.is_some() || effects.fifo_drained {
            self.handle_deferred_side_effects(id, effects.deferred, effects.fifo_drained);
        }
        !self.halted
    }

    #[cold]
    pub(super) fn check_riscv_interrupt(&mut self, id: u32) {
        let lines = self.irq_lines[id as usize];
        if lines != 0
            && let CpuCore::RiscV(h) = &self.core0
        {
            let pc = h.pc();
            self.halt_riscv(
                id,
                pc,
                format_args!("external interrupt {}", lines.trailing_zeros()),
            );
        }
    }
}
