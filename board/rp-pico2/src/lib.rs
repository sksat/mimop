//! Raspberry Pi Pico 2 board profile for the essiun RP2350 emulator.
//!
//! This crate provides `Pico2System`, a board-level wrapper around `Rp2350System`
//! with Pico 2-specific fixed wiring: LED on GPIO25, 40-pin header, USB-C.
//!
//! See DESIGN.md §10.11.

pub use essiun_core::time::Tick;
pub use essiun_rp2350 as rp2350;

use essiun_core::board::{BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult};
use essiun_rp2350::system::{ArchSel, Rp2350System};

/// GPIO25 — onboard LED (same pin as Pico 1).
const LED_GPIO: u8 = 25;

/// Raspberry Pi Pico 2 board system.
///
/// Phase R-2: delegates to the working single-core `Rp2350System`
/// (LED-blink vertical slice: bus + SIO GPIO + IO_BANK0 + UART).
pub struct Pico2System {
    pub system: Rp2350System,
}

impl Pico2System {
    pub fn new() -> Self {
        Self {
            system: Rp2350System::new(),
        }
    }

    /// LED on GPIO25: true if output-enabled and driven high.
    pub fn led_on(&self) -> bool {
        self.system.resolved_gpio.is_output_high(LED_GPIO)
    }

    pub fn with_arch(arch: ArchSel) -> Self {
        Self {
            system: Rp2350System::with_arch(arch),
        }
    }

    /// Access the underlying SoC (escape hatch, same pattern as PicoSystem).
    pub fn soc(&self) -> &Rp2350System {
        &self.system
    }

    pub fn soc_mut(&mut self) -> &mut Rp2350System {
        &mut self.system
    }
}

impl Default for Pico2System {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardSystem for Pico2System {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        // Full reset (tick, peripherals, halt state) before loading, per
        // the BoardSystem contract — preserving the configured ArchSel
        // (a `with_arch` board must not silently revert to ARM/ARM).
        self.system = Rp2350System::with_arch(self.system.arch_sel());
        let result = self.system.load_elf(data).map_err(|e| format!("{e}"))?;
        Ok(LoadResult {
            segments_loaded: result.segments_loaded,
            bytes_loaded: result.bytes_loaded,
            entry_point: result.entry_point,
        })
    }

    fn step_one(&mut self) -> bool {
        self.system.step_one()
    }

    fn run_until(&mut self, limit: Tick) {
        self.system.run_until(limit);
    }

    fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    fn current_tick(&self) -> Tick {
        self.system.current_tick()
    }

    fn sys_clk_hz(&self) -> u64 {
        150_000_000 // 150 MHz
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.uart0.drain_tx(),
            1 => self.system.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> LedStates {
        LedStates::Single { on: self.led_on() }
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        // R-2 slice resolves both lo (GPIO0-31) and hi (GPIO32-47) banks
        // via FUNCSEL. Combine into a single 48-bit view: hi bank bit `i`
        // (== GPIO `32 + i`) is placed at bit `32 + i` of the u64 word.
        let lo_out = u64::from(self.system.resolved_gpio.out());
        let lo_oe = u64::from(self.system.resolved_gpio.oe());
        let hi_out = u64::from(self.system.resolved_gpio_hi.out() & 0xFFFF) << 32;
        let hi_oe = u64::from(self.system.resolved_gpio_hi.oe() & 0xFFFF) << 32;
        GpioSnapshot::<u64> {
            output: lo_out | hi_out,
            output_enable: lo_oe | hi_oe,
            pin_count: 48,
        }
    }

    fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    fn profile_json(&self) -> String {
        "{}".to_string()
    }

    fn cpu_registers(&self) -> Box<dyn essiun_core::board::Registers> {
        // Phase R-1 will provide a real `ArmV8MRegisters` here. Until
        // then we return an empty stub so the Phase S-3 assertion DSL
        // can run against `--board pico2` without panicking. Any
        // `--assert 'r0 == 42'` against this board will fail with
        // "unknown variable 'r0'", not a process abort.
        Box::new(essiun_core::board::UnimplementedRegisters {
            arch_name: "ARMv8-M (stub)",
        })
    }

    fn read_memory(&self, addr: u64, width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }
}

impl BoardControl for Pico2System {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        match index {
            0 => self.system.uart0.inject_rx(byte),
            1 => self.system.uart1.inject_rx(byte),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pico2_default_state() {
        let sys = Pico2System::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert_eq!(sys.sys_clk_hz(), 150_000_000);
    }

    #[test]
    fn pico2_gpio_snapshot_48_pins() {
        let sys = Pico2System::new();
        let snap = sys.gpio_output_state();
        assert_eq!(snap.pin_count, 48);
    }

    #[test]
    fn pico2_uart_drain() {
        let mut sys = Pico2System::new();
        sys.system.uart0.inject_rx(b'A');
        sys.push_uart_rx(1, b'B');
        // RX injection doesn't affect TX drain
        assert!(sys.drain_uart_tx(0).is_empty());
        assert!(sys.drain_uart_tx(1).is_empty());
    }

    #[test]
    fn pico2_elf_not_yet() {
        let mut sys = Pico2System::new();
        assert!(sys.load_elf(&[]).is_err());
    }

    #[test]
    fn load_elf_preserves_arch_selection() {
        use essiun_rp2350::system::{Arch, CpuCore};
        let mut sys = Pico2System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        // Invalid ELF: load fails, but even the reset path must keep ArchSel.
        let _ = sys.load_elf(&[]);
        assert!(matches!(sys.system.core0, CpuCore::RiscV));
        assert!(matches!(sys.system.core1, CpuCore::Arm(_)));
    }
}
