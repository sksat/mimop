//! RP2350 SoC top-level system.
//!
//! Dual-architecture: each core slot holds either ARM Cortex-M33 or
//! RISC-V Hazard3, selected at construction time via `ArchSel`.
//! See DESIGN.md §10.9.
//!
//! Phase R-2 vertical slice: single-core ARM execution over the real bus
//! (rp-common `SimpleBus`), SIO GPIO, IO_BANK0 FUNCSEL resolution,
//! UART0/1 routing, and TIMER0/1 (without NVIC routing) — enough to run
//! LED-blink / UART firmware. NVIC, DMA, PIO and the RISC-V core arrive
//! in later R-steps; TIMER IRQ wiring lands in R-2-B alongside NVIC.

use essiun_core::bus::{BusAccessor, BusError};
use essiun_core::time::Tick;
use essiun_rp_common::bus::{MemoryMap, SimpleBus};
use essiun_rp_common::elf::{ElfError, ElfLoadResult};
use essiun_rp_common::gpio::GpioState;
use essiun_rp_common::io_bank::IoBank0;
use essiun_rp_common::write_kind::WriteKind;

use crate::cpu::execute::execute_one;
use crate::sio::{Sio, SioWriteEffect};
use crate::timer::{TIMER_SIZE, TIMER0_BASE, TIMER1_BASE, Timer};
use crate::uart::{UART0_BASE, UART1_BASE, Uart};

/// RP2350 memory-region geometry (datasheet §2.2).
pub const RP2350_MEMORY_MAP: MemoryMap = MemoryMap {
    rom_base: 0x0000_0000,
    rom_size: 32 * 1024, // 32KB boot ROM
    xip_base: 0x1000_0000,
    xip_size: 4 * 1024 * 1024, // 4MB (Pico 2 flash)
    sram_base: 0x2000_0000,
    sram_size: 520 * 1024, // 520KB
};

/// IO_BANK0 base on RP2350 (RP2040: 0x40014000).
const IO_BANK0_BASE: u32 = 0x4002_8000;
/// RP2350 bank0 GPIO count.
const GPIO_COUNT: usize = 48;
/// SIO register block (4KB window at the usual RP base).
const SIO_BASE: u32 = 0xD000_0000;
const SIO_END: u32 = 0xD000_1000;
/// PL011 register block size.
const UART_SIZE: u32 = 0x1000;
/// SIO FUNCSEL value.
const FUNCSEL_SIO: u8 = 5;

/// Per-core architecture selection (OTP ARCHSEL bit0=core0, bit1=core1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    Arm,
    RiscV,
}

/// Architecture selection for both cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchSel {
    pub core0: Arch,
    pub core1: Arch,
}

impl Default for ArchSel {
    fn default() -> Self {
        Self {
            core0: Arch::Arm,
            core1: Arch::Arm,
        }
    }
}

/// CPU core slot — either ARM Cortex-M33 or RISC-V Hazard3.
///
/// ARM variant holds the Cortex-M33 CPU state (Phase R-1).
/// RISC-V variant is still a placeholder (Phase R-1.5).
#[derive(Debug)]
pub enum CpuCore {
    /// ARM Cortex-M33 (ARMv8-M, Thumb-2, NVIC with 52 IRQ / 4-bit priority).
    Arm(crate::cpu::CpuState),
    /// RISC-V Hazard3 (RV32IMAC + Xh3, custom interrupt controller).
    RiscV,
}

/// RP2350 SoC system.
///
/// Phase R-2: core0 (ARM) executes over the real bus fabric. core1 is
/// constructed but dormant until the multicore step.
pub struct Rp2350System {
    pub core0: CpuCore,
    pub core1: CpuCore,
    pub bus: SimpleBus,
    pub sio: Sio,
    pub io_bank0: IoBank0,
    pub uart0: Uart,
    pub uart1: Uart,
    pub timer0: Timer,
    pub timer1: Timer,
    /// GPIO0-31 state after FUNCSEL resolution (what the pads drive).
    pub resolved_gpio: GpioState,
    /// GPIO32-47 state after FUNCSEL resolution (hi bank pads).
    ///
    /// Only the low 16 bits are meaningful (bit `i` = pin `32 + i`).
    pub resolved_gpio_hi: GpioState,
    gpio_dirty: bool,
    pub current_tick: Tick,
    halted: bool,
    halt_reason: Option<String>,
}

impl Rp2350System {
    pub fn new() -> Self {
        Self::with_arch(ArchSel::default())
    }

    pub fn with_arch(arch: ArchSel) -> Self {
        let core0 = match arch.core0 {
            Arch::Arm => CpuCore::Arm(crate::cpu::CpuState::default()),
            Arch::RiscV => CpuCore::RiscV,
        };
        let core1 = match arch.core1 {
            Arch::Arm => CpuCore::Arm(crate::cpu::CpuState::default()),
            Arch::RiscV => CpuCore::RiscV,
        };
        Self {
            core0,
            core1,
            bus: SimpleBus::with_map(&RP2350_MEMORY_MAP),
            sio: Sio::new(),
            io_bank0: IoBank0::new(IO_BANK0_BASE, GPIO_COUNT),
            uart0: Uart::new(),
            uart1: Uart::new(),
            timer0: Timer::new(),
            timer1: Timer::new(),
            resolved_gpio: GpioState::new(),
            resolved_gpio_hi: GpioState::new(),
            gpio_dirty: false,
            current_tick: Tick::ZERO,
            halted: false,
            halt_reason: None,
        }
    }

    /// The architecture selection this system was constructed with.
    pub fn arch_sel(&self) -> ArchSel {
        let of = |core: &CpuCore| match core {
            CpuCore::Arm(_) => Arch::Arm,
            CpuCore::RiscV => Arch::RiscV,
        };
        ArchSel {
            core0: of(&self.core0),
            core1: of(&self.core1),
        }
    }

    pub fn current_tick(&self) -> Tick {
        self.current_tick
    }

    pub fn is_halted(&self) -> bool {
        self.halted
    }

    pub fn halt_reason(&self) -> Option<&str> {
        self.halt_reason.as_deref()
    }

    /// Load an ELF and perform the Cortex-M reset sequence on core0.
    pub fn load_elf(&mut self, elf_data: &[u8]) -> Result<ElfLoadResult, ElfError> {
        let result = essiun_rp_common::elf::load_elf(&mut self.bus, elf_data)?;
        match &mut self.core0 {
            CpuCore::Arm(state) => {
                state.reg.pc = result.entry_point;
                state.reg.sp_main = result.initial_sp;
            }
            CpuCore::RiscV => {}
        }
        Ok(result)
    }

    /// Execute one core0 instruction. Returns `false` once halted.
    pub fn step_one(&mut self) -> bool {
        if self.halted {
            return false;
        }
        let CpuCore::Arm(state) = &mut self.core0 else {
            self.halted = true;
            self.halt_reason = Some("RISC-V core execution not implemented (R-1.5)".into());
            return false;
        };
        let mut gpio_dirty = self.gpio_dirty;
        let result = {
            let mut sys_bus = SystemBus {
                bus: &mut self.bus,
                sio: &mut self.sio,
                io_bank0: &mut self.io_bank0,
                uart0: &mut self.uart0,
                uart1: &mut self.uart1,
                timer0: &mut self.timer0,
                timer1: &mut self.timer1,
                tick: self.current_tick,
                core_id: 0,
                gpio_dirty: &mut gpio_dirty,
            };
            execute_one(state, &mut sys_bus, &())
        };
        self.gpio_dirty = gpio_dirty;
        match result {
            Ok(()) => {}
            Err(e) => {
                self.halted = true;
                self.halt_reason = Some(format!("cpu error: {e:?}"));
                return false;
            }
        }
        self.current_tick = Tick(self.current_tick.0 + 1);
        if self.gpio_dirty {
            self.resolve_gpio();
            self.gpio_dirty = false;
        }
        // Timer step: alarm match checks. NVIC routing is deferred to R-2-B,
        // so the returned fired-bitmask is intentionally dropped for now.
        if self.timer0.has_armed_alarms() {
            let _ = self.timer0.step(self.current_tick);
        }
        if self.timer1.has_armed_alarms() {
            let _ = self.timer1.step(self.current_tick);
        }
        true
    }

    /// Run until the tick limit or halt.
    pub fn run_until(&mut self, limit: Tick) {
        while self.current_tick < limit && self.step_one() {}
    }

    /// Re-derive pad output state from SIO GPIO + IO_BANK0 FUNCSEL.
    ///
    /// R-2 slice: only FUNCSEL=SIO sources are resolved (no PIO/UART pin
    /// muxing yet). Both banks are resolved:
    /// - lo bank (GPIO0-31) ← `sio.gpio`, into `resolved_gpio`.
    ///   The Pico 2 LED is GPIO25.
    /// - hi bank (GPIO32-47) ← `sio.gpio_hi`, into `resolved_gpio_hi`.
    ///   Hi-bank pin `32 + i` is encoded at bit `i` of the hi `GpioState`
    ///   (matches the SIO `GPIO_HI_*` register layout — bit 0 == GPIO32).
    fn resolve_gpio(&mut self) {
        let mut lo_out = 0u32;
        let mut lo_oe = 0u32;
        for pin in 0..32usize {
            if self.io_bank0.funcsel(pin) == FUNCSEL_SIO {
                let bit = 1u32 << pin;
                lo_out |= self.sio.gpio.out() & bit;
                lo_oe |= self.sio.gpio.oe() & bit;
            }
        }
        self.resolved_gpio.set_out(lo_out);
        self.resolved_gpio.set_oe(lo_oe);

        let mut hi_out = 0u32;
        let mut hi_oe = 0u32;
        for i in 0..16usize {
            let pin = 32 + i;
            if self.io_bank0.funcsel(pin) == FUNCSEL_SIO {
                let bit = 1u32 << i;
                hi_out |= self.sio.gpio_hi.out() & bit;
                hi_oe |= self.sio.gpio_hi.oe() & bit;
            }
        }
        self.resolved_gpio_hi.set_out(hi_out);
        self.resolved_gpio_hi.set_oe(hi_oe);
    }

    /// Read up to 8 bytes (little-endian) from the memory regions.
    /// Used by the board observation API / Phase S-3 assertion DSL.
    pub fn read_memory_u64(
        &self,
        addr: u64,
        width: essiun_core::assert_dsl::MemWidth,
    ) -> Option<u64> {
        let base = u32::try_from(addr).ok()?;
        let n = width.byte_count() as usize;
        let mut buf = [0u8; 8];
        for (i, slot) in buf.iter_mut().enumerate().take(n) {
            *slot = self.read_mem_u8(base.checked_add(i as u32)?)?;
        }
        Some(u64::from_le_bytes(buf))
    }

    fn read_mem_u8(&self, addr: u32) -> Option<u8> {
        let region = if self.bus.rom().contains(addr) {
            self.bus.rom()
        } else if self.bus.xip().contains(addr) {
            self.bus.xip()
        } else if self.bus.sram().contains(addr) {
            self.bus.sram()
        } else {
            return None;
        };
        region.read8(addr)
    }

    /// Non-destructive register dump for debugging.
    pub fn debug_summary(&self) -> String {
        match &self.core0 {
            CpuCore::Arm(state) => format!(
                "core0: PC={:#010x} SP={:#010x} | tick={} halted={}",
                state.reg.pc, state.reg.sp_main, self.current_tick.0, self.halted
            ),
            CpuCore::RiscV => "core0: RISC-V (not implemented)".to_string(),
        }
    }
}

impl Default for Rp2350System {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// MMIO decode + CPU bus (mirrors the rp2040 decode_mmio pattern, X-B0)
// ---------------------------------------------------------------------------

/// Address-decode result for the RP2350 MMIO space (R-2 subset). Pure
/// address math; access policy lives in the [`SystemBus`] match arms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MmioRegion {
    /// SIO (0xD0000000, 4KB): register offset. No atomic aliases.
    Sio { offset: u32 },
    /// System Control Space (0xE000E000-0xE000EFFF). NVIC / SysTick /
    /// SCB live here but are unimplemented in R-2; only a small set of
    /// silent-stub registers (e.g. `CPACR` at 0xE000ED88) are recognised
    /// so firmware that enables the FPU does not fault.
    Scs { offset: u32 },
    /// PPB above the SCS (debug / FPB / etc.) — not yet implemented in R-2.
    Ppb,
    /// UART0/UART1 (PL011). Offset 0x000 is the side-effect DR.
    Uart {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// TIMER0/TIMER1.
    Timer {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// Anything else: alias-stripped address for the IO_BANK0 scan.
    Other { addr: u32, write_kind: WriteKind },
}

/// Decode an MMIO address into region + offset + atomic-alias semantics.
fn decode_mmio(address: u32) -> MmioRegion {
    if (SIO_BASE..SIO_END).contains(&address) {
        return MmioRegion::Sio {
            offset: address - SIO_BASE,
        };
    }
    // System Control Space (0xE000E000-0xE000EFFF): SCS — NVIC, SysTick,
    // SCB. R-2 only stubs a few registers (notably CPACR @ 0xE000ED88
    // for FPU-enable writes); everything else inside this 4KB window
    // also lands here and is silent-stubbed (read=0, write accepted).
    if (0xE000_E000..0xE000_F000).contains(&address) {
        return MmioRegion::Scs {
            offset: address - 0xE000_E000,
        };
    }
    if address >= 0xE000_0000 {
        return MmioRegion::Ppb;
    }
    // APB atomic-alias decode (XOR/SET/CLR at +0x1000/+0x2000/+0x3000).
    let (write_kind, addr) = if (0x4000_0000..0x5000_0000).contains(&address) {
        WriteKind::from_apb_address(address)
    } else {
        (WriteKind::Normal, address)
    };
    if (UART0_BASE..UART0_BASE + UART_SIZE).contains(&addr) {
        return MmioRegion::Uart {
            index: 0,
            offset: addr - UART0_BASE,
            write_kind,
        };
    }
    if (UART1_BASE..UART1_BASE + UART_SIZE).contains(&addr) {
        return MmioRegion::Uart {
            index: 1,
            offset: addr - UART1_BASE,
            write_kind,
        };
    }
    if (TIMER0_BASE..TIMER0_BASE + TIMER_SIZE).contains(&addr) {
        return MmioRegion::Timer {
            index: 0,
            offset: addr - TIMER0_BASE,
            write_kind,
        };
    }
    if (TIMER1_BASE..TIMER1_BASE + TIMER_SIZE).contains(&addr) {
        return MmioRegion::Timer {
            index: 1,
            offset: addr - TIMER1_BASE,
            write_kind,
        };
    }
    MmioRegion::Other { addr, write_kind }
}

/// CPU view of the RP2350 bus fabric: memory regions via `SimpleBus`,
/// peripherals via [`decode_mmio`] routing.
struct SystemBus<'a> {
    bus: &'a mut SimpleBus,
    sio: &'a mut Sio,
    io_bank0: &'a mut IoBank0,
    uart0: &'a mut Uart,
    uart1: &'a mut Uart,
    timer0: &'a mut Timer,
    timer1: &'a mut Timer,
    tick: Tick,
    core_id: u32,
    gpio_dirty: &'a mut bool,
}

impl<'a> SystemBus<'a> {
    fn route_read32(&mut self, address: u32) -> Option<u32> {
        match decode_mmio(address) {
            MmioRegion::Sio { offset } => Some(self.sio.read(self.core_id, offset)),
            MmioRegion::Scs { offset: _ } => Some(0), // SCS silent stub (R-2)
            MmioRegion::Ppb => None,                  // NVIC not implemented in R-2
            MmioRegion::Uart { index, offset, .. } => {
                let uart = if index == 0 {
                    &mut self.uart0
                } else {
                    &mut self.uart1
                };
                if offset == 0x000 {
                    Some(uart.read_dr())
                } else {
                    Some(uart.read(offset))
                }
            }
            MmioRegion::Timer { index, offset, .. } => {
                let timer = if index == 0 {
                    &mut self.timer0
                } else {
                    &mut self.timer1
                };
                Some(timer.read(self.tick, offset))
            }
            MmioRegion::Other { addr, .. } => {
                if self.io_bank0.contains(addr) {
                    return Some(self.io_bank0.read(addr));
                }
                None
            }
        }
    }

    fn route_write32(&mut self, address: u32, value: u32) -> bool {
        match decode_mmio(address) {
            MmioRegion::Sio { offset } => {
                match self.sio.write(self.core_id, offset, value) {
                    SioWriteEffect::GpioDirty => *self.gpio_dirty = true,
                    SioWriteEffect::None => {}
                }
                true
            }
            MmioRegion::Scs { offset: _ } => true, // SCS silent stub (R-2)
            MmioRegion::Ppb => false,              // NVIC not implemented in R-2
            MmioRegion::Uart {
                index,
                offset,
                write_kind,
            } => {
                let uart = if index == 0 {
                    &mut self.uart0
                } else {
                    &mut self.uart1
                };
                let effective = if write_kind == WriteKind::Normal {
                    value
                } else {
                    write_kind.apply(uart.read(offset), value)
                };
                uart.write(offset, effective);
                true
            }
            MmioRegion::Timer {
                index,
                offset,
                write_kind,
            } => {
                let timer = if index == 0 {
                    &mut self.timer0
                } else {
                    &mut self.timer1
                };
                if write_kind == WriteKind::Normal {
                    timer.write(self.tick, offset, value);
                } else if !timer.alias_write(self.tick, offset, write_kind, value) {
                    // Plain RW registers: generic atomic RMW is correct.
                    let effective = write_kind.apply(timer.read(self.tick, offset), value);
                    timer.write(self.tick, offset, effective);
                }
                true
            }
            MmioRegion::Other { addr, write_kind } => {
                if self.io_bank0.contains(addr) {
                    if write_kind == WriteKind::Normal {
                        self.io_bank0.write(addr, value);
                    } else {
                        self.io_bank0
                            .write(addr, write_kind.apply(self.io_bank0.read(addr), value));
                    }
                    *self.gpio_dirty = true;
                    return true;
                }
                false
            }
        }
    }

    /// Native sub-word write for side-effect registers (UART DR): must not
    /// go through read-modify-write because read_dr pops the RX FIFO.
    fn route_write_native(&mut self, address: u32, value: u32) -> bool {
        match decode_mmio(address) {
            MmioRegion::Uart {
                index, offset: 0, ..
            } => {
                let uart = if index == 0 {
                    &mut self.uart0
                } else {
                    &mut self.uart1
                };
                uart.write(0x000, value);
                true
            }
            _ => false,
        }
    }
}

impl<'a> BusAccessor<()> for SystemBus<'a> {
    fn read8(&mut self, ctx: &(), address: u32) -> Result<u8, BusError> {
        if let Ok(v) = self.bus.read8(ctx, address) {
            return Ok(v);
        }
        if let Some(word) = self.route_read32(address & !3) {
            let byte_idx = address & 3;
            return Ok((word >> (byte_idx * 8)) as u8);
        }
        Err(BusError::Unmapped { address })
    }

    fn read16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
        if let Ok(v) = self.bus.read16(ctx, address) {
            return Ok(v);
        }
        if let Some(word) = self.route_read32(address & !3) {
            let hw_idx = (address >> 1) & 1;
            return Ok((word >> (hw_idx * 16)) as u16);
        }
        Err(BusError::Unmapped { address })
    }

    fn read32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
        if let Ok(v) = self.bus.read32(ctx, address) {
            return Ok(v);
        }
        self.route_read32(address)
            .ok_or(BusError::Unmapped { address })
    }

    fn write8(&mut self, ctx: &(), address: u32, value: u8) -> Result<(), BusError> {
        if self.bus.write8(ctx, address, value).is_ok() {
            return Ok(());
        }
        if self.route_write_native(address, value as u32) {
            return Ok(());
        }
        let word_addr = address & !3;
        if let Some(current) = self.route_read32(word_addr) {
            let byte_idx = address & 3;
            let mask = 0xFFu32 << (byte_idx * 8);
            let new_val = (current & !mask) | ((value as u32) << (byte_idx * 8));
            if self.route_write32(word_addr, new_val) {
                return Ok(());
            }
        }
        Err(BusError::Unmapped { address })
    }

    fn write16(&mut self, ctx: &(), address: u32, value: u16) -> Result<(), BusError> {
        if self.bus.write16(ctx, address, value).is_ok() {
            return Ok(());
        }
        if self.route_write_native(address, value as u32) {
            return Ok(());
        }
        let word_addr = address & !3;
        if let Some(current) = self.route_read32(word_addr) {
            let hw_idx = (address >> 1) & 1;
            let mask = 0xFFFFu32 << (hw_idx * 16);
            let new_val = (current & !mask) | ((value as u32) << (hw_idx * 16));
            if self.route_write32(word_addr, new_val) {
                return Ok(());
            }
        }
        Err(BusError::Unmapped { address })
    }

    fn write32(&mut self, ctx: &(), address: u32, value: u32) -> Result<(), BusError> {
        if self.bus.write32(ctx, address, value).is_ok() {
            return Ok(());
        }
        if self.route_write32(address, value) {
            return Ok(());
        }
        Err(BusError::Unmapped { address })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_arm_arm() {
        let sys = Rp2350System::new();
        assert!(matches!(sys.core0, CpuCore::Arm(_)));
        assert!(matches!(sys.core1, CpuCore::Arm(_)));
    }

    #[test]
    fn riscv_riscv() {
        let sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        });
        assert!(matches!(sys.core0, CpuCore::RiscV));
        assert!(matches!(sys.core1, CpuCore::RiscV));
    }

    #[test]
    fn mixed_arm_riscv() {
        let sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::Arm,
            core1: Arch::RiscV,
        });
        assert!(matches!(sys.core0, CpuCore::Arm(_)));
        assert!(matches!(sys.core1, CpuCore::RiscV));
    }

    #[test]
    fn initial_state() {
        let sys = Rp2350System::new();
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert!(!sys.is_halted());
        assert!(sys.halt_reason().is_none());
    }

    #[test]
    fn riscv_core0_halts_with_reason() {
        let mut sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        assert!(!sys.step_one());
        assert!(sys.halt_reason().unwrap().contains("RISC-V"));
    }

    #[test]
    fn funcsel_gates_resolved_gpio() {
        let mut sys = Rp2350System::new();
        // Drive GPIO25 from SIO without selecting FUNCSEL=SIO.
        sys.sio.write(0, 0x038, 1 << 25); // OE_SET
        sys.sio.write(0, 0x018, 1 << 25); // OUT_SET
        sys.resolve_gpio();
        assert!(!sys.resolved_gpio.is_output_high(25), "gated by FUNCSEL");
        // Select SIO for GPIO25 and re-resolve.
        sys.io_bank0.write(IO_BANK0_BASE + 0x004 + 25 * 8, 5);
        sys.resolve_gpio();
        assert!(sys.resolved_gpio.is_output_high(25));
    }

    #[test]
    fn decode_scs_region_covers_cpacr() {
        // CPACR lives at 0xE000ED88; the 4KB SCS window 0xE000E000-EFFF
        // must classify it (and any sibling SCB/NVIC/SysTick register)
        // as `Scs`.
        assert_eq!(decode_mmio(0xE000_ED88), MmioRegion::Scs { offset: 0xD88 });
        assert_eq!(decode_mmio(0xE000_E000), MmioRegion::Scs { offset: 0 });
        assert_eq!(decode_mmio(0xE000_EFFC), MmioRegion::Scs { offset: 0xFFC });
        // Beyond the SCS window we fall back to the generic PPB bucket
        // (e.g. ITM at 0xE000_0000).
        assert_eq!(decode_mmio(0xE000_0000), MmioRegion::Ppb);
        assert_eq!(decode_mmio(0xE000_F000), MmioRegion::Ppb);
    }

    #[test]
    fn cpacr_read_write_round_trip_via_system_bus() {
        let mut sys = Rp2350System::new();
        let mut gpio_dirty = false;
        let mut sys_bus = SystemBus {
            bus: &mut sys.bus,
            sio: &mut sys.sio,
            io_bank0: &mut sys.io_bank0,
            uart0: &mut sys.uart0,
            uart1: &mut sys.uart1,
            timer0: &mut sys.timer0,
            timer1: &mut sys.timer1,
            tick: sys.current_tick,
            core_id: 0,
            gpio_dirty: &mut gpio_dirty,
        };
        // Reads must return 0 and never raise BusError::Unmapped.
        assert_eq!(sys_bus.read32(&(), 0xE000_ED88).unwrap(), 0);
        // Writes must be accepted silently (firmware enables FPU via
        // CPACR[20:23] = 0xF, which we discard for the R-2 stub).
        sys_bus
            .write32(&(), 0xE000_ED88, 0x00F0_0000)
            .expect("CPACR write must succeed");
        // Read-after-write remains 0 — we do not retain CPACR bits.
        assert_eq!(sys_bus.read32(&(), 0xE000_ED88).unwrap(), 0);
    }

    #[test]
    fn hi_bank_funcsel_gates_resolved_gpio() {
        // Drive GPIO40 (hi-bank bit 8) from SIO without FUNCSEL=SIO.
        let mut sys = Rp2350System::new();
        sys.sio.write(0, 0x03C, 1 << 8); // GPIO_HI_OE_SET, hi bit8 == GPIO40
        sys.sio.write(0, 0x01C, 1 << 8); // GPIO_HI_OUT_SET, hi bit8 == GPIO40
        sys.resolve_gpio();
        assert!(
            !sys.resolved_gpio_hi.is_output_high(8),
            "hi bank gated by FUNCSEL"
        );

        // Select FUNCSEL=SIO for GPIO40 via IO_BANK0 (pin 40, CTRL @ +0x004 + 40*8).
        sys.io_bank0
            .write(IO_BANK0_BASE + 0x004 + 40 * 8, FUNCSEL_SIO as u32);
        sys.resolve_gpio();
        assert!(
            sys.resolved_gpio_hi.is_output_high(8),
            "hi bank drives pad once FUNCSEL=SIO"
        );
        // Lo bank must be untouched by hi-bank traffic.
        assert_eq!(sys.resolved_gpio.out(), 0);
        assert_eq!(sys.resolved_gpio.oe(), 0);
    }

    #[test]
    fn lo_and_hi_banks_are_independent() {
        let mut sys = Rp2350System::new();
        // Configure GPIO25 (lo bank) and GPIO32 (hi bank, hi bit0).
        sys.io_bank0
            .write(IO_BANK0_BASE + 0x004 + 25 * 8, FUNCSEL_SIO as u32);
        sys.io_bank0
            .write(IO_BANK0_BASE + 0x004 + 32 * 8, FUNCSEL_SIO as u32);
        sys.sio.write(0, 0x038, 1 << 25); // lo OE_SET
        sys.sio.write(0, 0x018, 1 << 25); // lo OUT_SET
        sys.sio.write(0, 0x03C, 1 << 0); // hi OE_SET, bit 0 == GPIO32
        sys.sio.write(0, 0x01C, 1 << 0); // hi OUT_SET, bit 0 == GPIO32
        sys.resolve_gpio();
        assert!(sys.resolved_gpio.is_output_high(25));
        assert!(sys.resolved_gpio_hi.is_output_high(0));
        // Stale bits do not leak across banks.
        assert_eq!(sys.resolved_gpio.out() & !(1 << 25), 0);
        assert_eq!(sys.resolved_gpio_hi.out() & !1, 0);

        // Clearing the lo bank only must not disturb hi.
        sys.sio.write(0, 0x020, 1 << 25); // lo OUT_CLR
        sys.resolve_gpio();
        assert!(!sys.resolved_gpio.is_output_high(25));
        assert!(
            sys.resolved_gpio_hi.is_output_high(0),
            "hi bank unaffected by lo write"
        );
    }

    #[test]
    fn hi_bank_oe_reflected_in_resolved_state() {
        let mut sys = Rp2350System::new();
        sys.io_bank0
            .write(IO_BANK0_BASE + 0x004 + 47 * 8, FUNCSEL_SIO as u32);
        // GPIO47 == hi bit 15.
        sys.sio.write(0, 0x034, 1 << 15); // GPIO_HI_OE
        sys.sio.write(0, 0x014, 1 << 15); // GPIO_HI_OUT
        sys.resolve_gpio();
        assert!(sys.resolved_gpio_hi.pin_oe(15));
        assert!(sys.resolved_gpio_hi.pin_out(15));
        assert!(sys.resolved_gpio_hi.is_output_high(15));
    }

    #[test]
    fn decode_sio_and_uart_regions() {
        assert_eq!(decode_mmio(0xD000_0018), MmioRegion::Sio { offset: 0x018 });
        assert!(matches!(
            decode_mmio(0x4007_0000),
            MmioRegion::Uart {
                index: 0,
                offset: 0,
                ..
            }
        ));
        assert!(matches!(
            decode_mmio(0x4007_8000),
            MmioRegion::Uart { index: 1, .. }
        ));
        // APB SET alias (+0x2000) on UART0 UARTCR.
        assert!(matches!(
            decode_mmio(0x4007_2030),
            MmioRegion::Uart {
                index: 0,
                offset: 0x030,
                write_kind: WriteKind::Set,
            }
        ));
        // IO_BANK0 lands in Other with alias stripped.
        assert!(matches!(
            decode_mmio(0x4002_80CC),
            MmioRegion::Other {
                addr: 0x4002_80CC,
                write_kind: WriteKind::Normal,
            }
        ));
    }

    #[test]
    fn decode_timer_regions() {
        // TIMER0 base.
        assert!(matches!(
            decode_mmio(0x400b_0028),
            MmioRegion::Timer {
                index: 0,
                offset: 0x028,
                write_kind: WriteKind::Normal,
            }
        ));
        // TIMER1 base.
        assert!(matches!(
            decode_mmio(0x400b_8028),
            MmioRegion::Timer {
                index: 1,
                offset: 0x028,
                ..
            }
        ));
        // APB SET alias (+0x2000) on TIMER0 INTE.
        assert!(matches!(
            decode_mmio(0x400b_2038),
            MmioRegion::Timer {
                index: 0,
                offset: 0x038,
                write_kind: WriteKind::Set,
            }
        ));
    }

    #[test]
    fn system_bus_routes_timer0_reads_and_writes() {
        let mut sys = Rp2350System::new();
        let mut dirty = false;
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            sio: &mut sys.sio,
            io_bank0: &mut sys.io_bank0,
            uart0: &mut sys.uart0,
            uart1: &mut sys.uart1,
            timer0: &mut sys.timer0,
            timer1: &mut sys.timer1,
            tick: Tick(0),
            core_id: 0,
            gpio_dirty: &mut dirty,
        };
        // Write ALARM0 at TIMER0 base + 0x10, then read it back through INTE/ARMED.
        sb.write32(&(), 0x400b_0010, 1234).unwrap();
        let armed = sb.read32(&(), 0x400b_0020).unwrap();
        assert_eq!(armed & 0x0F, 0x01, "TIMER0 ALARM0 should be armed");
        // Independent: TIMER1 ARMED must still be 0.
        let armed1 = sb.read32(&(), 0x400b_8020).unwrap();
        assert_eq!(armed1 & 0x0F, 0x00);
    }

    #[test]
    fn timer0_and_timer1_are_independent() {
        let mut sys = Rp2350System::new();
        sys.timer0.write(Tick(0), 0x10, 100); // arm TIMER0 alarm0
        assert!(sys.timer0.has_armed_alarms());
        assert!(!sys.timer1.has_armed_alarms());
        sys.timer1.write(Tick(0), 0x14, 200); // arm TIMER1 alarm1
        assert!(sys.timer1.has_armed_alarms());
        // Disarming TIMER0 must not affect TIMER1.
        sys.timer0.write(Tick(0), 0x20, 0x01);
        assert!(!sys.timer0.has_armed_alarms());
        assert!(sys.timer1.has_armed_alarms());
    }
}
