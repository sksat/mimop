use crate::{
    bus::{RAM, SIZE},
    system::System,
};
use mimop_core::{
    assert_dsl::MemWidth,
    board::{BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult, Registers},
    rtt_poller::{RttCapability, RttMemory, RttScanRange},
    time::Tick,
};
use mimop_stm32_mainline::{bus::PollBus, elf};
use std::marker::PhantomData;
pub trait Wiring {
    fn leds(low: u64) -> LedStates;
}
pub struct Board<W> {
    system: System,
    wiring: PhantomData<W>,
}
impl<W> Default for Board<W> {
    fn default() -> Self {
        Self {
            system: System::default(),
            wiring: PhantomData,
        }
    }
}
impl<W> Board<W> {
    pub fn executed(&self) -> u64 {
        self.system.executed
    }
}
impl<W: Wiring> BoardSystem for Board<W> {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        let mut system = System::default();
        let l = elf::load_elf(&mut system.bus, data).map_err(|e| e.to_string())?;
        system.boot();
        self.system = system;
        Ok(LoadResult {
            segments_loaded: l.segments_loaded,
            bytes_loaded: l.bytes_loaded,
            entry_point: l.entry,
        })
    }
    fn run_until(&mut self, end: Tick) {
        self.system.run(end)
    }
    fn step_one(&mut self) -> bool {
        self.system.run(Tick(self.system.tick.0 + 1));
        !self.is_halted()
    }
    fn current_tick(&self) -> Tick {
        self.system.tick
    }
    fn sys_clk_hz(&self) -> u64 {
        64_000_000
    }
    fn is_halted(&self) -> bool {
        self.system.halt.is_some()
    }
    fn halt_reason(&self) -> Option<&str> {
        self.system.halt.as_deref()
    }
    fn drain_uart_tx(&mut self, _: u8) -> Vec<u8> {
        vec![]
    }
    fn cpu_registers(&self) -> Box<dyn Registers> {
        Box::new(self.system.cpu.reg.clone())
    }
    fn read_memory(&self, a: u64, w: MemWidth) -> Option<u64> {
        self.system
            .bus
            .peek(a.try_into().ok()?, w.byte_count() as usize)
            .map(u64::from)
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        let [a, b] = &self.system.bus.ports;
        GpioSnapshot {
            output: u64::from(a.out) | (u64::from(b.out) << 32),
            output_enable: u64::from(a.dir) | (u64::from(b.dir) << 32),
            pin_count: 48,
        }
    }
    fn led_states(&self) -> LedStates {
        let g = self.gpio_output_state();
        W::leds(!g.output & g.output_enable)
    }
    fn rtt_capability(&mut self) -> Option<RttCapability<'_>> {
        Some(RttCapability {
            scan_range: RttScanRange {
                sram_base: RAM,
                sram_size: SIZE,
            },
            memory: self,
        })
    }
    fn debug_summary(&self) -> String {
        format!(
            "nRF52840 tick={} pc={:#x} instructions={} {}",
            self.system.tick.0,
            self.system.cpu.pc(),
            self.executed(),
            self.halt_reason().unwrap_or("")
        )
    }
    fn profile_json(&self) -> String {
        format!("{{\"instructions\":{}}}", self.executed())
    }
}
impl<W> BoardControl for Board<W> {
    fn push_uart_rx(&mut self, _: u8, _: u8) {}
}
impl<W> RttMemory for Board<W> {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let Some(src) = self.system.bus.ram.get(addr.wrapping_sub(RAM) as usize..) else {
            return 0;
        };
        let n = src.len().min(buf.len());
        buf[..n].copy_from_slice(&src[..n]);
        n
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        let Some(dst) = self
            .system
            .bus
            .ram
            .get_mut(addr.wrapping_sub(RAM) as usize..)
        else {
            return 0;
        };
        let n = dst.len().min(data.len());
        dst[..n].copy_from_slice(&data[..n]);
        n
    }
}
