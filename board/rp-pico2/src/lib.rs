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

/// GPIO25 — onboard LED (same pin as Pico 1). Used in Phase R-2.
#[allow(dead_code)]
const LED_GPIO: u8 = 25;

/// Raspberry Pi Pico 2 board system.
///
/// Skeleton for Phase R-0. Delegates to `Rp2350System` which is itself a stub.
pub struct Pico2System {
    pub system: Rp2350System,
}

impl Pico2System {
    pub fn new() -> Self {
        Self {
            system: Rp2350System::new(),
        }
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
    fn load_elf(&mut self, _data: &[u8]) -> Result<LoadResult, String> {
        // TODO: Phase R-1 — ELF loading with e_machine detection
        Err("RP2350 ELF loading not yet implemented".to_string())
    }

    fn step_one(&mut self) -> bool {
        // TODO: Phase R-2 — delegate to Rp2350System::step_one()
        false
    }

    fn run_until(&mut self, _limit: Tick) {
        // TODO: Phase R-2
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
        // TODO: read GPIO25 from resolved GPIO state
        LedStates::Single { on: false }
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        // TODO: Phase R-2 — read from resolved GPIO
        GpioSnapshot::<u64> {
            output: 0,
            output_enable: 0,
            pin_count: 48,
        }
    }

    fn debug_summary(&self) -> String {
        format!(
            "RP2350 Pico 2 (stub) tick={} halted={}",
            self.system.current_tick().0,
            self.system.is_halted(),
        )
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

    fn read_memory(&self, _addr: u64, _width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        // TODO: Phase R-2 — route to Rp2350System memory reads.
        None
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
}
