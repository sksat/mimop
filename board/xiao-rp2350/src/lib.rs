//! Seeeduino XIAO RP2350 board profile for the essiun RP2350 emulator.
//!
//! Skeleton for Phase R-0. XIAO RP2350 uses the RP2350 SoC with
//! RGB LED, NeoPixel, and a compact 14-pin header.

pub use essiun_core::time::Tick;
pub use essiun_rp2350 as rp2350;

use essiun_core::board::{BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult};
use essiun_rp2350::system::{ArchSel, Rp2350System};

/// Seeeduino XIAO RP2350 board system.
///
/// Skeleton for Phase R-0. Delegates to `Rp2350System` which is itself a stub.
pub struct XiaoRp2350System {
    pub system: Rp2350System,
}

impl XiaoRp2350System {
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

    pub fn soc(&self) -> &Rp2350System {
        &self.system
    }

    pub fn soc_mut(&mut self) -> &mut Rp2350System {
        &mut self.system
    }
}

impl Default for XiaoRp2350System {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardSystem for XiaoRp2350System {
    fn load_elf(&mut self, _data: &[u8]) -> Result<LoadResult, String> {
        Err("RP2350 ELF loading not yet implemented".to_string())
    }

    fn step_one(&mut self) -> bool {
        false
    }

    fn run_until(&mut self, _limit: Tick) {}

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
        150_000_000
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.uart0.drain_tx(),
            1 => self.system.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> LedStates {
        // TODO: RGB LED on GPIO17/16/25 (active-low, same as XIAO RP2040)
        LedStates::Rgb {
            red: false,
            green: false,
            blue: false,
        }
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        GpioSnapshot::<u64> {
            output: 0,
            output_enable: 0,
            pin_count: 48,
        }
    }

    fn debug_summary(&self) -> String {
        format!(
            "RP2350 XIAO RP2350 (stub) tick={} halted={}",
            self.system.current_tick().0,
            self.system.is_halted(),
        )
    }

    fn profile_json(&self) -> String {
        "{}".to_string()
    }

    fn cpu_registers(&self) -> Box<dyn essiun_core::board::Registers> {
        // See `rp-pico2` for rationale: empty stub so the Phase S-3
        // assertion DSL can run against this board until Phase R-1
        // lands real Cortex-M33 registers.
        Box::new(essiun_core::board::UnimplementedRegisters {
            arch_name: "ARMv8-M (stub)",
        })
    }

    fn read_memory(&self, _addr: u64, _width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        // TODO: Phase R-2 — route to Rp2350System memory reads.
        None
    }
}

impl BoardControl for XiaoRp2350System {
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
    fn default_state() {
        let sys = XiaoRp2350System::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert_eq!(sys.sys_clk_hz(), 150_000_000);
    }

    #[test]
    fn gpio_snapshot_48_pins() {
        let sys = XiaoRp2350System::new();
        let snap = sys.gpio_output_state();
        assert_eq!(snap.pin_count, 48);
    }

    #[test]
    fn rgb_led_default_off() {
        let sys = XiaoRp2350System::new();
        assert_eq!(
            sys.led_states(),
            LedStates::Rgb {
                red: false,
                green: false,
                blue: false,
            }
        );
    }
}
