use essiun_core::bus::BusAccessor;
use essiun_core::scheduler::{find_earliest_due, SubsystemId};
use essiun_core::time::{Tick, TickDelta};

use crate::bus::{MasterId, SimpleBus};
use crate::cpu::execute;
use crate::cpu::state::CpuState;
use crate::nvic::Nvic;
use crate::sio::{GpioState, Sio};
use crate::stubs::{ClocksStub, StubPeripheral};
use crate::timer::Timer;
use crate::uart::Uart;

/// Top-level RP2040 system emulator.
///
/// Owns all subsystems and coordinates scheduling using `find_earliest_due`
/// from essiun-core for deterministic tie-breaking.
pub struct Rp2040System {
    pub cpu: CpuState,
    pub bus: SimpleBus,
    pub nvic: Nvic,
    pub sio: Sio,
    pub timer: Timer,
    pub uart0: Uart,
    pub uart1: Uart,
    pub stubs: Vec<StubPeripheral>,
    pub clocks: ClocksStub,
    pub current_tick: Tick,
    /// Resolved physical GPIO pin state after merging all output sources
    /// (SIO, PIO0, PIO1) based on IO_BANK0 FUNCSEL per pin.
    /// Phase B: resolved = SIO output (no PIO yet).
    pub resolved_gpio: GpioState,
    halted: bool,
    /// Reason for halt, if any. Useful for debugging E2E test failures.
    halt_reason: Option<String>,
}

impl Rp2040System {
    pub fn new() -> Self {
        Self {
            cpu: CpuState::default(),
            bus: SimpleBus::new(),
            nvic: Nvic::new(),
            sio: Sio::new(),
            timer: Timer::new(),
            uart0: Uart::new(),
            uart1: Uart::new(),
            stubs: crate::stubs::create_all_stubs(),
            clocks: ClocksStub::new(),
            current_tick: Tick::ZERO,
            resolved_gpio: GpioState::new(),
            halted: false,
            halt_reason: None,
        }
    }

    /// Load an ELF binary and set up the CPU for execution.
    /// Reads initial SP and reset vector from the vector table (Cortex-M reset sequence).
    pub fn load_elf(&mut self, elf_data: &[u8]) -> Result<crate::elf::ElfLoadResult, crate::elf::ElfError> {
        let result = crate::elf::load_elf(&mut self.bus, elf_data)?;
        self.cpu.pc = result.entry_point;
        self.cpu.sp_main = result.initial_sp;
        self.nvic.write_reg(0xE000ED08, result.vtor); // Set VTOR
        Ok(result)
    }

    /// Execute one step: find the earliest due tick, drain ALL subsystems
    /// due at that tick in SubsystemId order, then advance time.
    ///
    /// Same-tick drain semantics (DESIGN.md §5.2): all subsystems whose
    /// `next_due == winner_tick` are stepped in SubsystemId priority order
    /// (CPU0 → DMA → PIO0 → PIO1 → Timer) before post-step settle and
    /// tick advancement.
    pub fn step_one(&mut self) -> Option<Tick> {
        if self.halted {
            return None;
        }

        // Build candidate list in SubsystemId order.
        // CPU is always due at current_tick.
        let timer_due = self.timer.next_due(self.current_tick);

        let candidates = [
            (SubsystemId::Cpu0, Some(self.current_tick)),
            (SubsystemId::Timer, timer_due),
        ];

        let (_winner_id, winner_tick) = find_earliest_due(&candidates)?;

        // Advance time to winner tick
        self.current_tick = winner_tick;

        // Drain all subsystems due at winner_tick in SubsystemId order.
        // Candidates are already sorted by SubsystemId.
        for &(id, due) in &candidates {
            if due == Some(winner_tick) {
                match id {
                    SubsystemId::Cpu0 => self.step_cpu(),
                    SubsystemId::Timer => {
                        self.timer.step(self.current_tick);
                    }
                    _ => {}
                }
            }
        }

        // Post-step settle: runs once after all same-tick subsystems
        // have been stepped.
        //
        // 1. Always re-step timer to catch alarms armed by CPU this tick.
        //    timer.step() is idempotent for already-disarmed alarms.
        self.timer.step(self.current_tick);
        // 2. Merge GPIO outputs from all sources.
        self.resolve_gpio();
        // 3. Sync peripheral IRQ lines to NVIC, then check for pending.
        self.settle_timer_irqs();
        self.check_pending_irqs();

        // Advance time by 1 tick (simplified cycle count)
        self.current_tick = self.current_tick + TickDelta(1);

        Some(self.current_tick)
    }

    /// Run until `limit` tick or halt.
    pub fn run_until(&mut self, limit: Tick) {
        while self.current_tick < limit && !self.halted {
            if self.step_one().is_none() {
                break;
            }
        }
    }

    /// Run until `limit` tick or halt, calling `observer` after each step.
    ///
    /// The observer sees the state after the full step (CPU execution,
    /// timer settle, IRQ arbitration, tick+1). This is the "post_step" point.
    pub fn run_until_with<F>(&mut self, limit: Tick, mut observer: F)
    where
        F: FnMut(&Rp2040System),
    {
        while self.current_tick < limit && !self.halted {
            if self.step_one().is_none() {
                break;
            }
            observer(self);
        }
    }

    fn step_cpu(&mut self) {
        // Execute one instruction using a SystemBus wrapper
        let result = {
            let mut sys_bus = SystemBus {
                bus: &mut self.bus,
                nvic: &mut self.nvic,
                sio: &mut self.sio,
                timer: &mut self.timer,
                uart0: &mut self.uart0,
                uart1: &mut self.uart1,
                stubs: &mut self.stubs,
                clocks: &mut self.clocks,
                current_tick: self.current_tick,
            };
            execute::execute_one(&mut self.cpu, &mut sys_bus, &MasterId::Cpu0)
        };

        match result {
            Ok(()) => {}
            Err(e) => {
                self.halt_reason = Some(format!(
                    "{:?} at PC={:#010x}, tick={}",
                    e, self.cpu.pc, self.current_tick.0
                ));
                self.halted = true;
            }
        }

        // Check for EXC_RETURN: BX wrote an EXC_RETURN pattern into PC
        if crate::cpu::exception::is_exc_return(self.cpu.pc) {
            let exc_return = self.cpu.pc;
            let _ = crate::cpu::exception::exception_return(
                &mut self.cpu,
                &mut self.bus,
                &MasterId::Cpu0,
                &mut self.nvic,
                exc_return,
            );
        }

        // NOTE: IRQ arbitration is NOT done here. It is deferred to step_one()
        // after all peripherals (timer, etc.) have been stepped, so that all
        // pending bits are visible before the single arbitration point.
    }

    /// Check for pending IRQs and enter exception if one is actionable.
    fn check_pending_irqs(&mut self) {
        let current_priority = if self.cpu.mode == crate::cpu::ExecMode::Handler {
            // Simplified: use priority 0 when in handler (no nested tracking yet)
            0u16
        } else {
            256 // Thread mode = lowest priority
        };

        if let Some((irq, _prio)) = self.nvic.highest_pending_irq(self.cpu.primask, current_priority) {
            let _ = crate::cpu::exception::exception_entry(
                &mut self.cpu,
                &mut self.bus,
                &MasterId::Cpu0,
                &mut self.nvic,
                irq,
            );
        }
    }

    /// Merge GPIO output sources into resolved physical pin state.
    ///
    /// On real RP2040, IO_BANK0 FUNCSEL selects which peripheral drives each pin:
    /// func 5 = SIO, func 6 = PIO0, func 7 = PIO1.
    /// Phase B: only SIO exists, so resolved = SIO output.
    /// Phase C will add PIO0/PIO1 merge based on per-pin FUNCSEL.
    fn resolve_gpio(&mut self) {
        // Phase B: resolved = SIO (no PIO sources yet)
        self.resolved_gpio.set_out(self.sio.gpio.out());
        self.resolved_gpio.set_oe(self.sio.gpio.oe());
        self.resolved_gpio.set_input(self.sio.gpio.input());
    }

    /// Post-step settle: sync timer IRQ lines to NVIC.
    ///
    /// RP2040 timer IRQs are level-triggered: INTS asserted means the IRQ
    /// line is high. On real Cortex-M0+, a level-sensitive interrupt only
    /// becomes pending when the signal is active AND the interrupt is not
    /// currently active (i.e., not being serviced). If we set pending while
    /// the IRQ is active, the pending bit latches and persists even after
    /// the handler clears the interrupt source, causing spurious re-entry.
    ///
    /// Therefore: only set pending for non-active IRQs. After exception
    /// return clears active, the next settle pass will re-sample INTS
    /// and re-pend if the source is still asserted.
    fn settle_timer_irqs(&mut self) {
        let ints = self.timer.read(self.current_tick, 0x40);
        for i in 0..4u8 {
            if ints & (1 << i) != 0 && !self.nvic.is_active(i) {
                self.nvic.set_pending(i);
            }
        }
    }

    pub fn is_halted(&self) -> bool {
        self.halted
    }

    /// Returns the halt reason, if the system was halted due to an error.
    pub fn halt_reason(&self) -> Option<&str> {
        self.halt_reason.as_deref()
    }

    /// Returns a debug summary useful for test failure messages.
    /// Includes PC, tick, halt status, and UART TX buffer contents.
    pub fn debug_summary(&self) -> String {
        let mut s = format!(
            "PC={:#010x} tick={} halted={}",
            self.cpu.pc, self.current_tick.0, self.halted
        );
        if let Some(reason) = &self.halt_reason {
            s.push_str(&format!(" reason={}", reason));
        }
        s.push_str(&format!(
            " gpio_out={:#010x} gpio_oe={:#010x}",
            self.resolved_gpio.out(), self.resolved_gpio.oe()
        ));
        s
    }
}

/// DMA bus accessor — borrows all system peripherals EXCEPT the DMA controller itself.
///
/// DMA is both a peripheral (CPU accesses its MMIO via SystemBus) and a bus master
/// (it reads/writes memory and other peripherals). Using SystemBus would require
/// borrowing &mut DmaController while it's already mutably borrowed for stepping.
/// DmaBus solves this by excluding DMA's own MMIO from the accessible address space.
///
/// Will be implemented in Phase C (C5/C6). Currently a skeleton type definition.
#[allow(dead_code)]
pub struct DmaBus<'a> {
    bus: &'a mut SimpleBus,
    nvic: &'a mut Nvic,
    sio: &'a mut Sio,
    timer: &'a mut Timer,
    uart0: &'a mut Uart,
    uart1: &'a mut Uart,
    stubs: &'a mut Vec<StubPeripheral>,
    clocks: &'a mut ClocksStub,
    current_tick: Tick,
    // NOTE: No DmaController field — DMA cannot access its own MMIO.
    // PIO0/PIO1 fields will be added in C6.
}

/// System bus wrapper that routes accesses to the correct peripheral.
/// This implements `BusAccessor<MasterId>` to give the CPU access to
/// all memory and peripherals.
struct SystemBus<'a> {
    bus: &'a mut SimpleBus,
    nvic: &'a mut Nvic,
    sio: &'a mut Sio,
    timer: &'a mut Timer,
    uart0: &'a mut Uart,
    uart1: &'a mut Uart,
    stubs: &'a mut Vec<StubPeripheral>,
    clocks: &'a mut ClocksStub,
    current_tick: Tick,
}

impl<'a> SystemBus<'a> {
    /// Strip APB SET/CLR/XOR alias bits for addresses in the APB range.
    fn strip_apb_alias(address: u32) -> u32 {
        if address >= 0x40000000 && address < 0x50200000 {
            address & !0x3000
        } else {
            address
        }
    }

    /// Native sub-word write for FIFO and side-effect registers.
    ///
    /// Certain registers (UART DR, PIO TXF) must NOT use read-modify-write
    /// because their read path has side effects (e.g., read_dr pops the RX FIFO).
    /// This method handles those registers directly, passing the value through
    /// to the peripheral's word-level write (which already extracts the relevant bits).
    /// Returns `true` if the address was handled natively.
    fn route_write_native(&mut self, address: u32, value: u32) -> bool {
        let addr = Self::strip_apb_alias(address);
        // UART0 DR (0x40034000)
        if addr == 0x40034000 {
            self.uart0.write(0x000, value);
            return true;
        }
        // UART1 DR (0x40038000)
        if addr == 0x40038000 {
            self.uart1.write(0x000, value);
            return true;
        }
        // PIO TXF registers will be added in Phase C (C6)
        false
    }

    fn route_read32(&mut self, address: u32) -> Option<u32> {
        // SIO (0xD0000000)
        if address >= 0xD0000000 && address < 0xD0000200 {
            return Some(self.sio.read(0, address - 0xD0000000));
        }
        // PPB / NVIC (0xE0000000)
        if address >= 0xE0000000 {
            return self.nvic.read_reg(address);
        }
        // Strip APB alias bits for peripheral reads
        let addr = Self::strip_apb_alias(address);
        // Timer (0x40054000, 4KB block)
        if addr >= 0x40054000 && addr < 0x40055000 {
            return Some(self.timer.read(self.current_tick, addr - 0x40054000));
        }
        // UART0 (0x40034000, 4KB block)
        if addr >= 0x40034000 && addr < 0x40035000 {
            let offset = addr - 0x40034000;
            if offset == 0x000 {
                return Some(self.uart0.read_dr());
            }
            return Some(self.uart0.read(offset));
        }
        // UART1 (0x40038000, 4KB block)
        if addr >= 0x40038000 && addr < 0x40039000 {
            let offset = addr - 0x40038000;
            if offset == 0x000 {
                return Some(self.uart1.read_dr());
            }
            return Some(self.uart1.read(offset));
        }
        // CLOCKS (0x40008000, 4KB block)
        if self.clocks.contains(addr) {
            return Some(self.clocks.read(addr));
        }
        // Stubs
        for stub in self.stubs.iter() {
            if stub.contains(addr) {
                return Some(stub.read(addr));
            }
        }
        None
    }

    fn route_write32(&mut self, address: u32, value: u32) -> bool {
        // SIO (has its own SET/CLR/XOR offsets in register layout)
        if address >= 0xD0000000 && address < 0xD0000200 {
            self.sio.write(address - 0xD0000000, value);
            return true;
        }
        // PPB / NVIC
        if address >= 0xE0000000 {
            return self.nvic.write_reg(address, value);
        }
        // Decode APB alias for peripheral writes
        let (write_kind, addr) = if address >= 0x40000000 && address < 0x50200000 {
            essiun_core::bus::WriteKind::from_apb_address(address)
        } else {
            (essiun_core::bus::WriteKind::Normal, address)
        };
        // Timer (0x40054000, 4KB block)
        if addr >= 0x40054000 && addr < 0x40055000 {
            let offset = addr - 0x40054000;
            let effective = if write_kind == essiun_core::bus::WriteKind::Normal {
                value
            } else {
                write_kind.apply(self.timer.read(self.current_tick, offset), value)
            };
            self.timer.write(self.current_tick, offset, effective);
            return true;
        }
        // UART0 (0x40034000, 4KB block)
        if addr >= 0x40034000 && addr < 0x40035000 {
            let offset = addr - 0x40034000;
            let effective = if write_kind == essiun_core::bus::WriteKind::Normal {
                value
            } else {
                write_kind.apply(self.uart0.read(offset), value)
            };
            self.uart0.write(offset, effective);
            return true;
        }
        // UART1 (0x40038000, 4KB block)
        if addr >= 0x40038000 && addr < 0x40039000 {
            let offset = addr - 0x40038000;
            let effective = if write_kind == essiun_core::bus::WriteKind::Normal {
                value
            } else {
                write_kind.apply(self.uart1.read(offset), value)
            };
            self.uart1.write(offset, effective);
            return true;
        }
        // CLOCKS (0x40008000, 4KB block)
        if self.clocks.contains(addr) {
            if write_kind == essiun_core::bus::WriteKind::Normal {
                self.clocks.write(addr, value);
            } else {
                self.clocks.write(addr, write_kind.apply(self.clocks.read(addr), value));
            }
            return true;
        }
        // Stubs
        for stub in self.stubs.iter_mut() {
            if stub.contains(addr) {
                if write_kind == essiun_core::bus::WriteKind::Normal {
                    stub.write(addr, value);
                } else {
                    stub.write(addr, write_kind.apply(stub.read(addr), value));
                }
                return true;
            }
        }
        false
    }
}

impl<'a> BusAccessor<MasterId> for SystemBus<'a> {
    fn read8(&mut self, ctx: &MasterId, address: u32) -> Result<u8, essiun_core::bus::BusError> {
        // Try memory first
        if let Ok(v) = self.bus.read8(ctx, address) {
            return Ok(v);
        }
        // Try peripherals (read32 and extract byte)
        if let Some(word) = self.route_read32(address & !3) {
            let byte_idx = (address & 3) as u32;
            return Ok((word >> (byte_idx * 8)) as u8);
        }
        Err(essiun_core::bus::BusError::Unmapped { address })
    }

    fn read16(&mut self, ctx: &MasterId, address: u32) -> Result<u16, essiun_core::bus::BusError> {
        if let Ok(v) = self.bus.read16(ctx, address) {
            return Ok(v);
        }
        if let Some(word) = self.route_read32(address & !3) {
            let hw_idx = (address >> 1) & 1;
            return Ok((word >> (hw_idx * 16)) as u16);
        }
        Err(essiun_core::bus::BusError::Unmapped { address })
    }

    fn read32(&mut self, ctx: &MasterId, address: u32) -> Result<u32, essiun_core::bus::BusError> {
        if let Ok(v) = self.bus.read32(ctx, address) {
            return Ok(v);
        }
        if let Some(v) = self.route_read32(address) {
            return Ok(v);
        }
        Err(essiun_core::bus::BusError::Unmapped { address })
    }

    fn write8(&mut self, ctx: &MasterId, address: u32, value: u8) -> Result<(), essiun_core::bus::BusError> {
        if self.bus.write8(ctx, address, value).is_ok() {
            return Ok(());
        }
        // Try native sub-word write for FIFO/side-effect registers first.
        // RMW is wrong for these: read_dr() pops the RX FIFO as a side effect.
        if self.route_write_native(address, value as u32) {
            return Ok(());
        }
        // Fallback: read-modify-write at word level for normal registers
        let word_addr = address & !3;
        if let Some(current) = self.route_read32(word_addr) {
            let byte_idx = (address & 3) as u32;
            let mask = 0xFF << (byte_idx * 8);
            let new_val = (current & !mask) | ((value as u32) << (byte_idx * 8));
            if self.route_write32(word_addr, new_val) {
                return Ok(());
            }
        }
        Err(essiun_core::bus::BusError::Unmapped { address })
    }

    fn write16(&mut self, ctx: &MasterId, address: u32, value: u16) -> Result<(), essiun_core::bus::BusError> {
        if self.bus.write16(ctx, address, value).is_ok() {
            return Ok(());
        }
        // Try native sub-word write for FIFO/side-effect registers first.
        if self.route_write_native(address, value as u32) {
            return Ok(());
        }
        // Fallback: read-modify-write at word level for normal registers
        let word_addr = address & !3;
        if let Some(current) = self.route_read32(word_addr) {
            let hw_idx = (address >> 1) & 1;
            let mask = 0xFFFF << (hw_idx * 16);
            let new_val = (current & !mask) | ((value as u32) << (hw_idx * 16));
            if self.route_write32(word_addr, new_val) {
                return Ok(());
            }
        }
        Err(essiun_core::bus::BusError::Unmapped { address })
    }

    fn write32(&mut self, ctx: &MasterId, address: u32, value: u32) -> Result<(), essiun_core::bus::BusError> {
        if self.bus.write32(ctx, address, value).is_ok() {
            return Ok(());
        }
        if self.route_write32(address, value) {
            return Ok(());
        }
        Err(essiun_core::bus::BusError::Unmapped { address })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_instructions(sys: &mut Rp2040System, pc: u32, instructions: &[u16]) {
        for (i, &hw) in instructions.iter().enumerate() {
            sys.bus.sram_mut().load(pc + (i as u32) * 2, &hw.to_le_bytes());
        }
        sys.cpu.pc = pc;
        sys.cpu.sp_main = 0x20042000;
    }

    #[test]
    fn simple_program() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #42
        // infinite loop: B -2 (0xE7FE)
        load_instructions(&mut sys, 0x20000000, &[0x202A, 0xE7FE]);

        // Step once
        sys.step_one();
        assert_eq!(sys.cpu.r[0], 42);
        assert_eq!(sys.cpu.pc, 0x20000002);
    }

    #[test]
    fn store_to_sram() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #42     (0x202A)
        // MOVS R1, #0      (0x2100) -- we'll pre-set R1
        // STR R0, [R1, #0] (0x6008)
        // B . (infinite loop) (0xE7FE)
        load_instructions(&mut sys, 0x20000000, &[0x202A, 0x6008, 0xE7FE]);
        sys.cpu.r[1] = 0x20000100;

        // Execute MOVS + STR
        sys.step_one();
        sys.step_one();

        // Verify SRAM
        assert_eq!(sys.bus.sram().read32(0x20000100), Some(42));
    }

    #[test]
    fn sio_cpuid_via_system() {
        let mut sys = Rp2040System::new();
        // We need instructions that read SIO CPUID and store the result
        // LDR R0, [R1, #0] (0x6808) -- R1 points to SIO CPUID
        // STR R0, [R2, #0] (0x6010) -- store to SRAM
        load_instructions(&mut sys, 0x20000000, &[0x6808, 0x6010, 0xE7FE]);
        sys.cpu.r[1] = 0xD0000000; // SIO base (CPUID)
        sys.cpu.r[2] = 0x20000100; // SRAM target

        // Execute LDR + STR
        sys.step_one();
        assert_eq!(sys.cpu.r[0], 0); // CPUID for core 0
        sys.step_one();
        assert_eq!(sys.bus.sram().read32(0x20000100), Some(0));
    }

    #[test]
    fn run_until_limit() {
        let mut sys = Rp2040System::new();
        // MOVS R0, #1   (0x2001)
        // ADDS R0, #1   (0x3001)
        // B -2          (0xE7FD) -- loop back to ADDS
        load_instructions(&mut sys, 0x20000000, &[0x2001, 0x3001, 0xE7FD]);

        // Run for 10 ticks (will execute several iterations)
        sys.run_until(Tick(10));
        assert!(sys.cpu.r[0] > 1); // R0 incremented multiple times
    }

    #[test]
    fn halts_on_undefined() {
        let mut sys = Rp2040System::new();
        load_instructions(&mut sys, 0x20000000, &[0xDEAD]); // undefined instruction
        sys.step_one();
        assert!(sys.is_halted());
    }

    #[test]
    fn resets_stub_accessible() {
        let mut sys = Rp2040System::new();
        // LDR R0, [R1, #0] -- read RESETS RESET_DONE
        load_instructions(&mut sys, 0x20000000, &[0x6808, 0xE7FE]);
        sys.cpu.r[1] = 0x4000C008; // RESET_DONE register

        sys.step_one();
        assert_eq!(sys.cpu.r[0], 0xFFFFFFFF);
    }

    #[test]
    fn same_tick_drain_cpu_and_timer() {
        // When timer alarm is already due at current_tick, both CPU and Timer
        // should be stepped in the same step_one() call. CPU first (lower SubsystemId).
        let mut sys = Rp2040System::new();
        // NOP (0xBF00), infinite loop (0xE7FE)
        load_instructions(&mut sys, 0x20000000, &[0xBF00, 0xE7FE]);

        // Set alarm0 to fire at 0us (already due at tick 0)
        sys.timer.write(Tick::ZERO, 0x10, 0); // alarm0 = 0us
        sys.timer.write(Tick::ZERO, 0x38, 1); // INTE = alarm0 enabled

        // Timer should be due at current_tick (alarm already past)
        assert_eq!(sys.timer.next_due(sys.current_tick), Some(Tick::ZERO));

        // step_one() should drain both CPU and Timer at tick 0
        sys.step_one();

        // CPU executed NOP: PC advanced
        assert_eq!(sys.cpu.pc, 0x20000002);
        // Timer alarm fired: raw_ints set, NVIC should have pending IRQ
        // (but IRQ entry may have already happened in check_pending_irqs)
        // Verify alarm was processed (disarmed)
        assert_eq!(sys.timer.read(sys.current_tick, 0x20), 0, "alarm should be disarmed");
    }
}
