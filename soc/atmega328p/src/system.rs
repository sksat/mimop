//! ATmega328P system emulator.
//!
//! Owns CPU, flash, data bus, GPIO, and USART. Provides step_one() scheduler.

pub(crate) mod clock;
mod observe;
pub(crate) mod supply;
use mimop::board::UartRxAccept;
use mimop::time::Tick;

use crate::adc::AvrAdc;
use crate::analog_comparator::AvrAnalogComparator;
use crate::bus::{Atmega328pBus, AvrBusCtx};
use crate::cpu::decode::{self, Decoded, DecodedInsn};
use crate::cpu::decode_cache::{self, Class, DecodeCache};
use crate::cpu::execute::{self, ExecError, ExecResult, PC_MASK};
use crate::cpu::state::AvrCpuState;
use crate::eeprom::AvrEeprom;
use crate::extint::AvrExtInt;
use crate::gpio::AvrGpio;
use crate::interrupt;
use crate::spi::AvrSpi;
use crate::timer::{Timer8, Timer16, TimerBase, TimerIrq};
use crate::twi::{AvrTwi, EmptyBus, I2cBus};
use crate::usart::{AvrUsart, RxEnqueue, RxFrame};
use crate::watchdog::AvrWatchdog;

/// Flash size for ATmega328P (32KB = 16K words).
pub const FLASH_SIZE: usize = 32768;
/// CALL, RET and RETI take four cycles; a taken skip takes at most 1 + 2.
const MAX_INSN_CYCLES: u64 = 4;

// Peripheral-owned addresses for the reference sync test, in ascending order.
#[cfg(test)]
const PERIPHERAL_IO_ADDRS: &[u32] = &[
    0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2b, 0x35, 0x36, 0x37, 0x3b, 0x3c, 0x3d, 0x3f,
    0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x4c, 0x4d, 0x4e, 0x50, 0x54, 0x5d, 0x5e,
    0x5f, 0x60, 0x68, 0x69, 0x6b, 0x6c, 0x6d, 0x6e, 0x6f, 0x70, 0x78, 0x79, 0x7a, 0x7b, 0x7c, 0x7e,
    0x7f, 0x80, 0x81, 0x82, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x8b, 0xb0, 0xb1, 0xb2, 0xb3,
    0xb4, 0xb6, 0xb8, 0xb9, 0xba, 0xbb, 0xbc, 0xbd, 0xc0, 0xc1, 0xc2, 0xc4, 0xc5, 0xc6,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum IoRegister {
    Slow,
    ReadOnly,
    Gpior,
    Gpio,
    Timer0,
    Timer1,
    Timer2,
    Adc,
    Adcl,
    Adch,
    Usart,
    Udr,
}

const IO_REGISTERS: [IoRegister; 224] = {
    use IoRegister::*;
    let mut table = [Slow; 224];
    let mut addr = 0x20;
    while addr <= 0xff {
        table[addr - 0x20] = match addr {
            0x23 | 0x26 | 0x29 | 0xc0 | 0xc4 | 0xc5 => ReadOnly,
            0x24 | 0x25 | 0x27 | 0x28 | 0x2a | 0x2b => Gpio,
            0x3e | 0x4a | 0x4b => Gpior,
            0x35 | 0x44..=0x48 | 0x6e => Timer0,
            0x36 | 0x6f | 0x80..=0x82 => Timer1,
            0x37 | 0x70 | 0xb0..=0xb4 => Timer2,
            0x78 => Adcl,
            0x79 => Adch,
            0x7a..=0x7c | 0x7e => Adc,
            0xc1 | 0xc2 => Usart,
            0xc6 => Udr,
            _ => Slow,
        };
        addr += 1;
    }
    table
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccessKind {
    Read,
    Write,
    Rmw,
}

enum WindowExit {
    Deadline,
    NotEligible(Decoded),
    OutOfFlash,
    Halted,
}

struct WindowIo {
    addr: u32,
    register: IoRegister,
    kind: AccessKind,
}

/// SPM reaches the flash controller through the slow step only. A decoded
/// variant of its own would add an arm to the execution loop.
const SPM: u16 = 0x95e8;

impl WindowIo {
    fn classify(insn: DecodedInsn, cpu: &AvrCpuState) -> Option<Self> {
        use AccessKind::*;
        use DecodedInsn::*;
        let (addr, kind) = match insn {
            In { a, .. } | Sbic { a, .. } | Sbis { a, .. } => (u16::from(a) + 0x20, Read),
            Out { a, .. } => (u16::from(a) + 0x20, Write),
            Sbi { a, .. } | Cbi { a, .. } => (u16::from(a) + 0x20, Rmw),
            Lds { .. }
            | LdX { .. }
            | LdXInc { .. }
            | LdXDec { .. }
            | LdYInc { .. }
            | LdYDec { .. }
            | LddY { .. }
            | LdZInc { .. }
            | LdZDec { .. }
            | LddZ { .. } => (decode_cache::mem_address(insn, cpu), Read),
            Sts { .. }
            | StX { .. }
            | StXInc { .. }
            | StXDec { .. }
            | StYInc { .. }
            | StYDec { .. }
            | StdY { .. }
            | StZInc { .. }
            | StZDec { .. }
            | StdZ { .. } => (decode_cache::mem_address(insn, cpu), Write),
            _ => return None,
        };
        Self::at(addr, kind)
    }

    fn at(addr: u16, kind: AccessKind) -> Option<Self> {
        use IoRegister::*;
        let register = *IO_REGISTERS.get(usize::from(addr.checked_sub(0x20)?))?;
        match register {
            Slow => None,
            ReadOnly | Adcl | Adch if kind != AccessKind::Read => None,
            _ => Some(Self {
                addr: u32::from(addr),
                register,
                kind,
            }),
        }
    }

    fn has_effect(&self) -> bool {
        self.kind != AccessKind::Read
            || matches!(
                self.register,
                IoRegister::Adcl | IoRegister::Adch | IoRegister::Udr
            )
    }
}

/// ATmega328P system.
pub struct Atmega328pSystem {
    pub(crate) silicon: crate::errata::Silicon,
    pub cpu: AvrCpuState,
    pub flash: Vec<u8>,
    pub flash_controller: crate::flash_controller::AvrFlashController,
    /// Data bus and register mirror. The register shadow is synced on slow
    /// steps only and can lag fast CPU steps. Observe live data with
    /// [`Self::read_memory_u64`] or `Board::read_memory`.
    pub bus: Atmega328pBus,
    decode_cache: DecodeCache,
    pub gpio: AvrGpio,
    pub usart0: AvrUsart,
    pub timer0: Timer8,
    pub timer1: Timer16,
    pub timer2: Timer8,
    pub adc: AvrAdc,
    pub ac: AvrAnalogComparator,
    pub spi: AvrSpi,
    pub twi: AvrTwi,
    /// The declarations of the components on `spi` and `twi`.
    pub(crate) wired: Vec<(mimop::bus_component::BusComponentSpec, u8)>,
    pub eeprom: AvrEeprom,
    pub extint: AvrExtInt,
    pub wdt: AvrWatchdog,
    /// TWI/I2C bus model. Defaults to an empty bus (all NACKs);
    /// tests inject a slave model via [`Atmega328pSystem::set_twi_bus`].
    twi_bus: Box<dyn I2cBus>,
    /// Host model state cannot be serialized. True after set_twi_bus.
    custom_twi_bus: bool,
    pub current_tick: Tick,
    pub(crate) halted: bool,
    pub(crate) halt_reason: Option<String>,
    pub(crate) power: Power,
    /// AVR spec: interrupts are not taken until after the instruction following
    /// SEI/RETI. This flag suppresses IRQ check for one step after I flag is set.
    pub(crate) irq_inhibit: bool,
    /// CPU cycles not yet applied to peripherals. Zero at every public boundary.
    pub(crate) pin_edges: Option<Vec<(u64, u64, u64)>>,
    pub(crate) periph_lag: u64,
    /// Instructions executed inside run_until windows (diagnostic only).
    window_insns: u64,
    window_io_accesses: u64,
    /// Snapshot of TCNT1H/ICR1H before instruction execution.
    /// Used for TEMP latch when firmware reads the low byte.
    pub(crate) timer1_tcnt_h_snap: u8,
    pub(crate) timer1_icr_h_snap: u8,
    /// Snapshot of the ADC 10-bit result before instruction execution.
    /// Used to arm the ADCL/ADCH atomic-read latch with the value the CPU
    /// actually observed, even if a conversion completes during the same step.
    pub(crate) adc_result_snap: u16,
    /// Snapshot of SPSR before instruction execution. Used to arm the
    /// SPIF/WCOL clear latch with the status the CPU actually read, even if a
    /// transfer completes during the same step's ticks.
    pub(crate) spi_spsr_snap: u8,
}

impl Atmega328pSystem {
    pub fn inject_reg_xor(
        &mut self,
        core: u8,
        reg: &str,
        xor: u32,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let mask = mimop::fault::register_xor_mask(reg, true)
            .ok_or_else(|| InputError::InvalidArgument(format!("register {reg}")))?;
        if core != 0 || xor == 0 || xor & !mask != 0 {
            return Err(InputError::InvalidArgument(format!(
                "register XOR {reg} on core {core}"
            )));
        }
        match reg {
            "sreg" => self.cpu.sreg ^= xor as u8,
            "sp" => self.cpu.sp ^= xor as u16,
            "pc" => self.cpu.pc ^= xor,
            _ => {
                let n: usize = reg[1..]
                    .parse()
                    .map_err(|_| InputError::InvalidArgument(format!("register {reg}")))?;
                self.cpu.r[n] ^= xor as u8;
            }
        }
        Ok(())
    }

    pub fn inject_flash_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        if xor == 0 || addr >= self.flash.len() as u64 {
            return Err(InputError::InvalidArgument(format!(
                "flash XOR at {addr:#x}"
            )));
        }
        self.flash[addr as usize] ^= xor;
        self.decode_cache = DecodeCache::new();
        Ok(())
    }
    pub fn new() -> Self {
        Self::with_errata(mimop::errata::ErrataConfig::new(
            crate::errata::REGISTRY.default,
        ))
        .expect("default ATmega328P")
    }
    pub fn variant(&self) -> mimop::errata::ChipVariant {
        self.silicon.variant
    }
    pub fn errata(&self) -> mimop::errata::ErrataSet {
        self.silicon.set
    }
    /// Whether the firmware met the condition of this erratum, which prints a warning.
    pub fn erratum_warned(&self, erratum: mimop::errata::ErratumIndex) -> bool {
        use crate::errata::{ACME_MUX, OSC32K, TWI_SETUP};
        match erratum {
            OSC32K => self.timer2.warned_osc,
            TWI_SETUP => self.silicon.warned,
            ACME_MUX => self.adc.warned_disconnect,
            _ => false,
        }
    }
    pub fn with_errata(
        config: mimop::errata::ErrataConfig,
    ) -> Result<Self, mimop::errata::ErrataError> {
        Self::with_resolved(crate::errata::REGISTRY.configure(&config)?)
    }
    pub(crate) fn with_resolved(
        resolved: mimop::errata::ResolvedErrata,
    ) -> Result<Self, mimop::errata::ErrataError> {
        let (variant, set) = resolved.for_registry(&crate::errata::REGISTRY)?;
        let mut system = Self {
            silicon: crate::errata::Silicon {
                variant,
                set,
                twdr_tick: None,
                warned: false,
            },
            cpu: AvrCpuState::new(),
            flash: vec![0xff; FLASH_SIZE],
            flash_controller: Default::default(),
            bus: Atmega328pBus::new(),
            decode_cache: DecodeCache::new(),
            gpio: AvrGpio::default(),
            usart0: AvrUsart::new(),
            timer0: Timer8::new(),
            timer1: Timer16::new(),
            timer2: Timer8::new_timer2(),
            adc: AvrAdc::new(),
            ac: AvrAnalogComparator::new(),
            spi: AvrSpi::new(),
            twi: AvrTwi::new(),
            wired: Vec::new(),
            eeprom: AvrEeprom::new(),
            extint: AvrExtInt::new(),
            wdt: AvrWatchdog::new(),
            twi_bus: Box::new(EmptyBus),
            custom_twi_bus: false,
            current_tick: Tick(0),
            halted: false,
            halt_reason: None,
            power: Power::default(),
            irq_inhibit: false,
            periph_lag: 0,
            pin_edges: None,
            window_insns: 0,
            window_io_accesses: 0,
            timer1_tcnt_h_snap: 0,
            timer1_icr_h_snap: 0,
            adc_result_snap: 0,
            spi_spsr_snap: 0,
        };
        system.adc.mux_erratum = set.has(crate::errata::ACME_MUX);
        system.timer2.osc_erratum = set.has(crate::errata::OSC32K);
        Ok(system)
    }

    pub fn is_halted(&self) -> bool {
        self.halted
    }

    /// Number of instructions executed inside run_until windows.
    #[doc(hidden)]
    pub fn window_insns(&self) -> u64 {
        self.window_insns
    }

    /// Number of classified data I/O accesses executed inside run_until windows.
    #[doc(hidden)]
    pub fn window_io_accesses(&self) -> u64 {
        self.window_io_accesses
    }

    /// Inject the TWI/I2C bus model (replaces the default
    /// empty bus). Used to wire a simulated slave for firmware tests.
    pub fn set_twi_bus(&mut self, bus: Box<dyn I2cBus>) {
        self.twi_bus = bus;
        self.custom_twi_bus = true;
    }

    pub fn halt_reason(&self) -> Option<&str> {
        self.halt_reason.as_deref().or_else(|| {
            self.waiting_external()
                .then_some("DORMANT waiting for external input")
        })
    }

    /// Fetch the (up to) two instruction words at word address `pc`, packed
    /// as word1 in the low half and word2 in the high half. `None` means the
    /// first word is incomplete. Comparing `pc` with `flash.len() / 2` first
    /// keeps `pc * 2` from overflowing on 32-bit hosts for arbitrary u32 PCs.
    #[inline]
    fn fetch(flash: &[u8], pc: usize) -> Option<u32> {
        if pc >= flash.len() / 2 {
            return None;
        }
        let byte_addr = pc * 2; // PC is word-addressed, flash is byte-addressed
        if let Some(b) = flash.get(byte_addr..byte_addr + 4) {
            Some(u32::from_le_bytes(b.try_into().unwrap()))
        } else {
            Self::fetch_tail(flash, byte_addr)
        }
    }

    #[cold]
    #[inline(never)]
    fn fetch_tail(flash: &[u8], byte_addr: usize) -> Option<u32> {
        let word1 = u16::from_le_bytes([flash[byte_addr], flash[byte_addr + 1]]);
        let word2 = if byte_addr + 3 < flash.len() {
            u16::from_le_bytes([flash[byte_addr + 2], flash[byte_addr + 3]])
        } else {
            0
        };
        Some(u32::from(word1) | (u32::from(word2) << 16))
    }

    /// Stop on an instruction that did not complete. The caller has already
    /// advanced PC past it.
    #[cold]
    fn halt_on(&mut self, error: ExecError) {
        self.halted = true;
        // The flash controller leaves its reason here before it fails a step.
        let flash = self.halt_reason.take();
        self.halt_reason = Some(match error {
            ExecError::Bus(error) => format!("Bus error: {error:?}"),
            ExecError::Unsupported { opcode } => {
                self.cpu.pc -= 1;
                let name = flash.unwrap_or_else(|| match opcode {
                    0x95F8 => "SPM".into(),
                    _ => format!("opcode 0x{opcode:04X}"),
                });
                let address = self.cpu.pc * 2;
                format!("unsupported: {name} at byte address 0x{address:04X}")
            }
        });
    }

    #[cold]
    fn flash_error(&mut self, reason: &str) -> ExecError {
        self.halt_reason = Some(reason.into());
        ExecError::Unsupported { opcode: SPM }
    }

    fn execute_slow(&mut self, insn: DecodedInsn) -> Result<ExecResult, ExecError> {
        use DecodedInsn::*;
        let pc = self.cpu.pc - 1;
        let z = self.cpu.z_reg();
        let now = self.current_tick.0;
        let cycles = match insn {
            Break if self.debugwire_enabled() => {
                self.halted = true;
                self.halt_reason = Some("debugWIRE BREAK".into());
                1
            }
            Unknown { opcode: SPM } => {
                let data = u16::from_le_bytes([self.cpu.r[0], self.cpu.r[1]]);
                if let Err(reason) = self.flash_controller.spm(pc, z, data, now) {
                    return Err(self.flash_error(reason));
                }
                4
            }
            Lpm | LpmZ { .. } | LpmZInc { .. } => {
                let d = match insn {
                    LpmZ { d } | LpmZInc { d } => d,
                    _ => 0,
                };
                self.cpu.r[d as usize] = match self.flash_controller.lpm(pc, z, now, &self.flash) {
                    Ok(byte) => byte,
                    Err(reason) => return Err(self.flash_error(reason)),
                };
                if matches!(insn, LpmZInc { .. }) {
                    self.cpu.set_z_reg(z.wrapping_add(1));
                }
                3
            }
            _ => {
                return execute::execute(
                    &mut self.cpu,
                    &mut self.bus,
                    &AvrBusCtx,
                    &self.flash,
                    insn,
                );
            }
        };
        Ok(ExecResult {
            cycles,
            skip_next: false,
        })
    }
    #[inline]
    fn flash_blocks_fetch(&mut self) -> bool {
        self.flash_controller.busy() && self.busy_flash_blocks_fetch()
    }

    #[cold]
    fn busy_flash_blocks_fetch(&mut self) -> bool {
        if self.flash_controller.stalled() || self.flash_controller.rww_blocked() {
            if self.flash_controller.stalled() {
                self.current_tick.0 += 1;
                self.advance_peripherals(1);
                self.finish_step(self.cpu.flag(crate::cpu::state::SREG_I));
                return true;
            }
            if self.cpu.pc < crate::flash_controller::NRWW {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "fetch from RWW while RWWSB set at word {:#x}",
                    self.cpu.pc
                ));
                return true;
            }
        }
        false
    }
    /// Execute one instruction.
    ///
    /// Fetch → decode → advance PC → execute → sync peripherals → advance tick.
    pub fn step_one(&mut self) -> Option<Tick> {
        debug_assert_eq!(self.periph_lag, 0);
        if self.halted {
            return None;
        }

        if self.power.paused {
            self.advance_sleep_to(self.current_tick.0 + 1);
            return (!self.halted).then_some(self.current_tick);
        }
        self.step_awake()
    }

    fn step_awake(&mut self) -> Option<Tick> {
        if self.flash_blocks_fetch() {
            return (!self.halted).then_some(self.current_tick);
        }
        let mut pc = self.cpu.pc as usize;
        let packed = match Self::fetch(&self.flash, pc) {
            Some(packed) => packed,
            None => {
                self.cpu.pc &= PC_MASK;
                pc = self.cpu.pc as usize;
                Self::fetch(&self.flash, pc)?
            }
        };

        let entry = self.decode_cache.get(pc, packed);
        let Decoded { insn, words } = entry.decoded;
        let fast = entry.always_eligible || decode_cache::eligible(entry.class, insn, &self.cpu);

        // Advance PC by instruction size BEFORE execute (contract: execute sees next-PC)
        self.cpu.pc += words as u32;

        let i_flag_before =
            self.cpu.flag(crate::cpu::state::SREG_I) && !matches!(insn, DecodedInsn::Reti);

        // PINx bit strobes need no read or peripheral mirror, even when an OC
        // override hides the PORT latch that the instruction toggles.
        if let DecodedInsn::Sbi {
            a: a @ (3 | 6 | 9),
            b,
        } = insn
        {
            self.current_tick.0 += 2;
            self.advance_peripherals(2);
            let before = self.gpio.read_pins();
            self.gpio.io_write(32 + u32::from(a), 1 << b);
            self.gpio.note_write(before, self.current_tick.0);
            self.finish_step(i_flag_before);
            return (!self.halted).then_some(self.current_tick);
        }
        // Sync CPU registers → bus register shadow, and peripheral state → I/O regs
        if !fast {
            self.bus.reg_shadow = self.cpu.r;
            self.sync_io_to_bus();
            self.show_synchronized_pins(insn);
            self.bus.clear_dirty(); // After sync so pre_snapshot reflects current state
        }

        let result = if fast {
            Self::fast_execute(&mut self.cpu, &mut self.bus, &self.flash, insn)
        } else {
            self.execute_slow(insn)
        };

        match result {
            Ok(ExecResult { cycles, skip_next }) => {
                // Merge: apply only bus-written registers back to cpu.r
                if !fast {
                    for i in 0..32 {
                        if self.bus.reg_dirty[i] {
                            self.cpu.r[i] = self.bus.reg_shadow[i];
                        }
                    }
                }
                // Advance tick BEFORE syncing timer registers, so writes from
                // this instruction don't retroactively affect elapsed cycles.
                let mut step_cycles = cycles as u64;

                if skip_next {
                    let skip_pc = (self.cpu.pc & PC_MASK) as usize;
                    let skip_byte = skip_pc * 2;
                    if skip_byte + 1 < self.flash.len() {
                        let skip_word =
                            u16::from_le_bytes([self.flash[skip_byte], self.flash[skip_byte + 1]]);
                        let extra = decode_cache::skip_words(skip_word);
                        self.cpu.pc += extra as u32;
                        // Add extra cycles: +1 for 1-word, +2 for 2-word
                        step_cycles += extra as u64;
                        self.current_tick = Tick(self.current_tick.0 + step_cycles);
                    } else {
                        self.current_tick = Tick(self.current_tick.0 + step_cycles);
                    }
                } else {
                    self.current_tick = Tick(self.current_tick.0 + step_cycles);
                }

                // Tick timers BEFORE syncing register writes, so that writes from
                // this instruction (e.g. OUT TCCR0B) don't affect elapsed cycles.
                self.advance_peripherals(step_cycles);

                if !fast {
                    self.sync_bus_to_peripherals(true);
                    if matches!(insn, DecodedInsn::Sleep) && self.power.smcr & 1 != 0 {
                        self.enter_sleep();
                        return (!self.halted).then_some(self.current_tick);
                    }
                }

                self.finish_step(i_flag_before);

                if self.halted {
                    None
                } else {
                    Some(self.current_tick)
                }
            }
            Err(e) => {
                self.halt_on(e);
                None
            }
        }
    }

    // Measured: without inline(always), blink/step_one costs +2.8% Ir and
    // timer IRQ run_until +1.7% (DESIGN.md §12.1 ATmega328P 5.). This
    // depends on LLVM inlining decisions; re-measure if the shape changes.
    #[inline(always)]
    fn finish_step(&mut self, i_flag_before: bool) {
        // Sample GPIO pins AFTER bus → GPIO sync so a same-instruction
        // write to PORTx / DDRx that drives a PCINT- or INT-enabled pin
        // is detected by `check_interrupts()` below, instead of being
        // delayed by one instruction.
        self.observe_extint_pins();

        // One instruction executes after the I flag was set, and always after
        // RETI (section 7.7). Callers pass false for RETI.
        let i_flag_after = self.cpu.flag(crate::cpu::state::SREG_I);
        if !i_flag_before && i_flag_after {
            self.irq_inhibit = true;
        }

        // A pending watchdog system reset preempts any other IRQ that
        // might also be pending this step. Real hardware drops the
        // CPU into the reset vector immediately; firmware never sees
        // an ISR entry on a cycle where the WDT also fires reset, so
        // we must NOT push a return PC onto the stack nor clear any
        // peripheral's interrupt flag in this step.
        if self.wdt.take_pending_reset() {
            self.wdt_system_reset();
            return;
        }
        if self.irq_inhibit {
            self.irq_inhibit = false;
            return;
        }
        let start = self.current_tick.0;
        self.check_interrupts();
        if self.current_tick.0 != start {
            self.advance_peripherals(self.current_tick.0 - start);
            if self.wdt.take_pending_reset() {
                self.wdt_system_reset();
            } else {
                self.observe_extint_pins();
            }
        }
    }

    /// The unoptimised per-step reference used by differential tests; observably identical to step_one.
    pub fn step_one_reference(&mut self) -> Option<Tick> {
        debug_assert_eq!(self.periph_lag, 0);
        if self.halted {
            return None;
        }

        if self.power.paused {
            self.advance_sleep_to(self.current_tick.0 + 1);
            return (!self.halted).then_some(self.current_tick);
        }
        if self.flash_blocks_fetch() {
            return (!self.halted).then_some(self.current_tick);
        }
        self.cpu.pc &= PC_MASK;
        let byte_addr = self.cpu.pc as usize * 2;
        let word1 = u16::from_le_bytes([self.flash[byte_addr], self.flash[byte_addr + 1]]);

        let word2 = if byte_addr + 3 < self.flash.len() {
            u16::from_le_bytes([self.flash[byte_addr + 2], self.flash[byte_addr + 3]])
        } else {
            0
        };

        let Decoded { insn, words } = decode::decode(word1, word2);

        // Advance PC by instruction size BEFORE execute (contract: execute sees next-PC)
        self.cpu.pc += words as u32;

        let i_flag_before =
            self.cpu.flag(crate::cpu::state::SREG_I) && !matches!(insn, DecodedInsn::Reti);

        // Sync CPU registers → bus register shadow, and peripheral state → I/O regs
        self.bus.reg_shadow = self.cpu.r;
        self.sync_io_to_bus();
        self.show_synchronized_pins(insn);
        self.bus.clear_dirty(); // After sync so pre_snapshot reflects current state

        let result = self.execute_slow(insn);

        match result {
            Ok(ExecResult { cycles, skip_next }) => {
                // Merge: apply only bus-written registers back to cpu.r
                for i in 0..32 {
                    if self.bus.reg_dirty[i] {
                        self.cpu.r[i] = self.bus.reg_shadow[i];
                    }
                }
                // Advance tick BEFORE syncing timer registers, so writes from
                // this instruction don't retroactively affect elapsed cycles.
                let mut step_cycles = cycles as u64;

                if skip_next {
                    let skip_pc = (self.cpu.pc & PC_MASK) as usize;
                    let skip_byte = skip_pc * 2;
                    if skip_byte + 1 < self.flash.len() {
                        let skip_word =
                            u16::from_le_bytes([self.flash[skip_byte], self.flash[skip_byte + 1]]);
                        let skip_decoded = decode::decode(skip_word, 0);
                        self.cpu.pc += skip_decoded.words as u32;
                        // Add extra cycles: +1 for 1-word, +2 for 2-word
                        let extra = skip_decoded.words;
                        step_cycles += extra as u64;
                        self.current_tick = Tick(self.current_tick.0 + step_cycles);
                    } else {
                        self.current_tick = Tick(self.current_tick.0 + step_cycles);
                    }
                } else {
                    self.current_tick = Tick(self.current_tick.0 + step_cycles);
                }

                // Tick timers BEFORE syncing register writes, so that writes from
                // this instruction (e.g. OUT TCCR0B) don't affect elapsed cycles.
                // Peripheral ticks don't touch GPIO pins, so pin-change observation
                // is deferred until after `sync_bus_to_peripherals()` below — that
                // way an OUT PORTx / DDRx in this same instruction is visible to
                // the pin-change / external-interrupt sampler in the same step.
                self.tick_peripherals_per_cycle(step_cycles);

                self.sync_bus_to_peripherals(false);
                if matches!(insn, DecodedInsn::Sleep) && self.power.smcr & 1 != 0 {
                    self.enter_sleep();
                    return (!self.halted).then_some(self.current_tick);
                }

                // Sample GPIO pins AFTER bus → GPIO sync so a same-instruction
                // write to PORTx / DDRx that drives a PCINT- or INT-enabled pin
                // is detected by `check_interrupts()` below, instead of being
                // delayed by one instruction.
                self.observe_extint_pins();

                // AVR spec: if I flag was just set (SEI/RETI/OUT SREG),
                // interrupts are inhibited for one more instruction.
                let i_flag_after = self.cpu.flag(crate::cpu::state::SREG_I);
                if !i_flag_before && i_flag_after {
                    self.irq_inhibit = true;
                }

                // A pending watchdog system reset preempts any other IRQ that
                // might also be pending this step. Real hardware drops the
                // CPU into the reset vector immediately; firmware never sees
                // an ISR entry on a cycle where the WDT also fires reset, so
                // we must NOT push a return PC onto the stack nor clear any
                // peripheral's interrupt flag in this step.
                let mut irq_cycles: u32;
                if self.wdt.reset_pending() {
                    self.wdt.take_pending_reset();
                    self.wdt_system_reset();
                    irq_cycles = 0;
                } else {
                    let tick_before_irq = self.current_tick.0;
                    if self.irq_inhibit {
                        self.irq_inhibit = false;
                    } else {
                        self.check_interrupts();
                    }

                    // Tick timers during interrupt entry latency (if IRQ was taken)
                    irq_cycles = (self.current_tick.0 - tick_before_irq) as u32;
                    self.tick_peripherals_per_cycle(irq_cycles as u64);

                    // The IRQ-entry ticks above can themselves latch a fresh
                    // watchdog reset (e.g. WDT timed out during the 4-cycle
                    // entry latency). Honor it now so we still reach the
                    // reset vector this step.
                    if self.wdt.take_pending_reset() {
                        self.wdt_system_reset();
                        irq_cycles = 0;
                    }
                }
                if irq_cycles > 0 {
                    self.observe_extint_pins();
                }

                if self.halted {
                    None
                } else {
                    Some(self.current_tick)
                }
            }
            Err(e) => {
                self.halt_on(e);
                None
            }
        }
    }

    #[inline(always)]
    fn cpu_io(cpu: &mut AvrCpuState, insn: DecodedInsn) -> Option<ExecResult> {
        match insn {
            DecodedInsn::In {
                d,
                a: a @ 0x3d..=0x3f,
            } => {
                cpu.r[d as usize] = match a {
                    0x3d => cpu.sp as u8,
                    0x3e => (cpu.sp >> 8) as u8,
                    _ => cpu.sreg,
                };
                Some(ExecResult {
                    cycles: 1,
                    skip_next: false,
                })
            }
            DecodedInsn::Out {
                a: a @ 0x3d..=0x3f,
                r,
            } => {
                let value = cpu.r[r as usize];
                match a {
                    0x3d => cpu.sp = (cpu.sp & 0xff00) | u16::from(value),
                    0x3e => cpu.sp = (cpu.sp & 0x00ff) | (u16::from(value) << 8),
                    _ => cpu.sreg = value,
                }
                Some(ExecResult {
                    cycles: 1,
                    skip_next: false,
                })
            }
            _ => None,
        }
    }

    // Out-of-line copy shared by step_one and window_io_step; run_pure_window
    // inlines the executor body directly.
    #[inline(never)]
    fn fast_execute(
        cpu: &mut AvrCpuState,
        bus: &mut Atmega328pBus,
        flash: &[u8],
        insn: DecodedInsn,
    ) -> Result<ExecResult, ExecError> {
        match Self::cpu_io(cpu, insn) {
            Some(result) => Ok(result),
            None => execute::execute_inline(cpu, bus, &AvrBusCtx, flash, insn),
        }
    }

    fn any_pending_irq(&self) -> bool {
        self.timer0.timsk & self.timer0.tifr & 7 != 0
            || self.timer1.timsk & self.timer1.tifr & 0x27 != 0
            || self.timer2.timsk & self.timer2.tifr & 7 != 0
            || self.extint.any_pending()
            || self.usart0.irq_pending()
            || self.adc.pending_irq()
            || self.spi.pending_irq()
            || self.twi.pending_irq()
            || self.flash_controller.pending_irq()
            || (self.eeprom.pending_irq() && !self.flash_controller.enabled())
            || self.ac.pending_irq()
            || self.wdt.pending_irq()
    }

    #[inline(always)]
    fn capture_input(&self) -> bool {
        if self.ac.acic_enabled() {
            self.ac.compute_aco(
                self.adc.acme(),
                self.adc.aden(),
                self.adc.selected_channel_mv(),
            )
        } else {
            self.gpio.portb.read_pin() & 1 != 0
        }
    }
    #[inline(always)]
    fn coupled(&self) -> bool {
        self.adc.source() != 0 || !self.timer1.capture_settled(self.capture_input())
    }
    #[cold]
    fn observe_trigger(&mut self) {
        let high = match self.adc.source() {
            1 => self.peripheral_io_view(0x50).unwrap() & 16 != 0,
            2 => self.extint.io_read_raw(0x3c).unwrap() & 1 != 0,
            3 => self.timer0.tifr & 2 != 0,
            4 => self.timer0.tifr & 1 != 0,
            5 => self.timer1.tifr & 4 != 0,
            6 => self.timer1.tifr & 1 != 0,
            7 => self.timer1.tifr & 32 != 0,
            _ => return,
        };
        self.adc.observe_trigger(high);
    }
    /// First cycle on which the ordinary step tail could have work to do.
    /// Predictions are recomputed because callers can mutate public peripheral state.
    fn window_budget(&self) -> u64 {
        if self.any_pending_irq()
            || self.wdt.reset_pending()
            || self.cpu.wdr_pending
            || self.coupled()
        {
            return 0;
        }
        if self.extint.observation_would_change(
            self.gpio.portb.read_pin(),
            self.gpio.portc.read_pin(),
            self.gpio.portd.read_pin(),
        ) {
            return 0;
        }
        let acme = self.adc.acme();
        let aden = self.adc.aden();
        if !self.ac.stable_low()
            && self
                .ac
                .observation_would_change(acme, aden, self.adc.selected_channel_mv())
        {
            return 0;
        }
        let mut timer_deadline = if self.timer0.timsk | self.timer1.timsk | self.timer2.timsk == 0 {
            u64::MAX
        } else {
            self.timer0
                .next_irq_event_in()
                .min(self.timer1.next_irq_event_in())
                .min(self.timer2.next_irq_event_in())
        };
        if self.timer_pins() || self.serial_pins() {
            timer_deadline =
                timer_deadline.min(self.pin_deadline(Clocks::active(self.stopped_modules())));
        }
        // No instruction window fits before this interrupt.
        if timer_deadline <= MAX_INSN_CYCLES {
            return 1;
        }
        [
            timer_deadline,
            self.usart0.next_irq_event_in(),
            self.adc.next_irq_event_in(),
            self.spi.next_event_in(),
            self.twi.next_event_in(),
            self.eeprom.next_event_in(),
            self.flash_controller.next_event_in(self.current_tick.0),
            self.wdt.next_event_in(),
            self.extint.next_flag().saturating_sub(self.current_tick.0),
        ]
        .into_iter()
        .min()
        .unwrap_or(u64::MAX)
    }

    /// Execute through a deadline with the same final instruction and overshoot
    /// as repeated calls to step_one. The CPU window never reaches a cycle that
    /// could raise an interrupt; masked ADC/RX completions are advanced lazily.
    pub fn run_until(&mut self, limit: Tick) {
        self.run_cycles::<false>(limit)
    }
    pub(crate) fn run_cycles<const STOP: bool>(&mut self, limit: Tick) {
        let hz = self.sys_clk_hz();
        while self.current_tick < limit && !self.halted && (!STOP || self.sys_clk_hz() == hz) {
            debug_assert_eq!(self.periph_lag, 0);
            if self.power.paused {
                self.advance_sleep_to(limit.0);
                continue;
            }
            let mut due = limit
                .0
                .min(self.current_tick.0.saturating_add(self.window_budget()));
            if due.saturating_sub(self.current_tick.0) <= MAX_INSN_CYCLES {
                if self.step_awake().is_none() {
                    break;
                }
                continue;
            }
            while let WindowExit::NotEligible(decoded) =
                self.run_pure_window(due.saturating_sub(MAX_INSN_CYCLES))
            {
                let Some(io) = WindowIo::classify(decoded.insn, &self.cpu) else {
                    break;
                };
                if !self.window_io_step(decoded, io, limit, &mut due) {
                    break;
                }
            }
            self.flush_window_lag();
            if !self.halted && self.current_tick.0 < due && self.step_awake().is_none() {
                break;
            }
        }
        debug_assert_eq!(self.periph_lag, 0);
    }

    fn run_pure_window(&mut self, stop: u64) -> WindowExit {
        // irq_inhibit is false on entry: finish_step consumes the flag in the
        // same step that sets it, so the old per-instruction set/clear pair was
        // a no-op.
        debug_assert!(!self.irq_inhibit);
        let cpu = &mut self.cpu;
        let bus = &mut self.bus;
        // A slice, not &Vec: the loop then keeps flash's pointer and length
        // as loop-invariant values instead of reloading them through the Vec.
        let flash: &[u8] = &self.flash;
        let cache = &mut self.decode_cache;
        let start_tick = self.current_tick.0;
        let mut tick = start_tick;
        let mut window_insns = 0u64;
        let flash_len = flash.len();
        let exit = 'window: {
            while tick < stop {
                let pc = cpu.pc as usize;
                let packed = match Self::fetch(flash, pc) {
                    Some(packed) => packed,
                    None => break 'window WindowExit::OutOfFlash,
                };
                let entry = cache.get(pc, packed);
                let Decoded { insn, words } = entry.decoded;
                if entry.class != Class::Pure {
                    if entry.class == Class::CpuIo {
                        cpu.pc += words as u32;
                        tick += u64::from(Self::cpu_io(cpu, insn).unwrap().cycles);
                        window_insns += 1;
                        continue;
                    }
                    if !decode_cache::eligible(entry.class, insn, cpu) {
                        break 'window WindowExit::NotEligible(entry.decoded);
                    }
                }
                cpu.pc += words as u32;
                let result = execute::execute_inline(cpu, bus, &AvrBusCtx, flash, insn);
                let ExecResult { cycles, skip_next } = match result {
                    Ok(result) => result,
                    Err(e) => {
                        // Eligibility excludes bus errors; retain a defensive stop.
                        self.halt_on(e);
                        break 'window WindowExit::Halted;
                    }
                };
                let mut step_cycles = u64::from(cycles);
                if skip_next {
                    let skip_pc = (cpu.pc & PC_MASK) as usize;
                    if skip_pc < flash_len / 2 {
                        let skip_byte = skip_pc * 2;
                        let skip_word =
                            u16::from_le_bytes([flash[skip_byte], flash[skip_byte + 1]]);
                        let extra = decode_cache::skip_words(skip_word);
                        cpu.pc += u32::from(extra);
                        step_cycles += u64::from(extra);
                    }
                }
                debug_assert!(step_cycles <= MAX_INSN_CYCLES);
                tick += step_cycles;
                window_insns += 1;
            }
            WindowExit::Deadline
        };
        self.current_tick = Tick(tick);
        self.periph_lag += tick - start_tick;
        self.window_insns += window_insns;
        exit
    }

    #[inline(never)]
    fn window_io_step(
        &mut self,
        decoded: Decoded,
        io: WindowIo,
        limit: Tick,
        due: &mut u64,
    ) -> bool {
        let Decoded { insn, words } = decoded;
        let flash_len = self.flash.len();
        // A pure write needs only one advance, through the instruction's
        // last cycle with the previous timer and pad configuration.
        if io.kind != AccessKind::Write && io.register != IoRegister::Gpior {
            self.flush_window_lag();
            let byte = if io.register == IoRegister::Adc {
                self.adc.io_read_raw(io.addr)
            } else {
                self.peripheral_io_view(io.addr)
            }
            .unwrap();
            self.bus.io_write(io.addr, byte);
            if io.register == IoRegister::ReadOnly {
                self.show_synchronized_pins(insn);
            }
        }
        let snapshot = if io.register == IoRegister::Adcl {
            self.adc.observable_result()
        } else {
            0
        };
        self.window_io_accesses += 1;
        self.cpu.pc += words as u32;
        let i_before =
            self.cpu.flag(crate::cpu::state::SREG_I) && !matches!(insn, DecodedInsn::Reti);
        let ExecResult { cycles, skip_next } =
            match Self::fast_execute(&mut self.cpu, &mut self.bus, &self.flash, insn) {
                Ok(result) => result,
                Err(e) => {
                    // Eligibility excludes bus errors; retain a defensive stop.
                    self.halt_on(e);
                    return false;
                }
            };
        let mut step_cycles = u64::from(cycles);
        if skip_next {
            let skip_pc = (self.cpu.pc & PC_MASK) as usize;
            if skip_pc < flash_len / 2 {
                let skip_byte = skip_pc * 2;
                let skip_word =
                    u16::from_le_bytes([self.flash[skip_byte], self.flash[skip_byte + 1]]);
                let extra = decode_cache::skip_words(skip_word);
                self.cpu.pc += u32::from(extra);
                step_cycles += u64::from(extra);
            }
        }
        debug_assert!(step_cycles <= MAX_INSN_CYCLES);
        self.current_tick.0 += step_cycles;
        self.window_insns += 1;
        self.periph_lag += step_cycles;
        if io.has_effect() {
            let budget = self.apply_window_effect(io, snapshot);
            *due = limit.0.min(self.current_tick.0.saturating_add(budget));
            if budget == 0 {
                // finish_step can reset the chip. Returning false ends the
                // window, so the stale `due` only admits one self-contained
                // step_one before run_until recomputes the budget.
                self.finish_step(i_before);
                return false;
            }
        }
        debug_assert!(!self.irq_inhibit);
        true
    }

    fn flush_window_lag(&mut self) {
        let cycles = std::mem::take(&mut self.periph_lag);
        if cycles != 0 {
            self.advance_peripherals(cycles);
        }
    }

    /// Check the tail/deadline only after all instruction cycles have elapsed
    /// with the old configuration and the access effect has been applied.
    /// With peripherals synchronized, a positive budget guarantees an idle tail.
    fn apply_window_effect(&mut self, io: WindowIo, snapshot: u16) -> u64 {
        use IoRegister::*;
        self.flush_window_lag();
        let addr = io.addr;
        if self.power.prr != 0 && sleep::frozen(self.stopped_modules(), addr) {
            return self.window_budget();
        }
        let byte = self.bus.io_read(addr);
        match io.register {
            Gpio => {
                let before = self.gpio.read_pins();
                match addr {
                    0x24 => self.gpio.portb.set_ddr(byte),
                    0x25 => self.gpio.portb.set_port(byte),
                    0x27 => self.gpio.portc.set_ddr(byte),
                    0x28 => self.gpio.portc.set_port(byte),
                    0x2a => self.gpio.portd.set_ddr(byte),
                    0x2b => self.gpio.portd.set_port(byte),
                    _ => unreachable!(),
                }
                self.gpio.note_write(before, self.current_tick.0);
            }
            Gpior => {}
            Timer0 => {
                if addr == 0x45 {
                    self.select_external_clock(addr, byte);
                }
                self.timer0.io_write(TimerBase::Timer0, addr, byte);
                self.refresh_oc();
            }
            Timer1 => {
                if addr == 0x81 {
                    self.select_external_clock(addr, byte);
                }
                self.timer1.io_write(addr, byte);
                self.refresh_oc();
            }
            Timer2 => {
                self.timer2.io_write(TimerBase::Timer2, addr, byte);
                self.refresh_oc();
            }
            Adc => {
                self.adc.io_write(addr, byte);
                if addr == 0x7e {
                    self.refresh_digital_inputs();
                }
            }
            Adcl => self.adc.arm_read_latch(snapshot),
            Adch => self.adc.release_read_latch(),
            Udr if io.kind == AccessKind::Read => self.usart0.consume_rx(),
            Udr | Usart => {
                self.usart0.io_write(addr, byte);
                self.observe_usart();
            }
            ReadOnly | Slow => unreachable!(),
        }
        if io.register == Gpio {
            self.observe_serial();
        }

        self.window_budget()
    }

    fn refresh_digital_inputs(&mut self) {
        self.gpio.portc.set_didr(self.adc.didr0());
        self.gpio.portd.set_didr(self.ac.didr1() << 6);
    }

    fn select_external_clock(&mut self, addr: u32, v: u8) {
        if v & 6 != 6 {
            return;
        }
        let pd = self.gpio.portd.read_pin();
        if addr == 0x45 && self.timer0.tccrb & 6 != 6 {
            self.timer0.wave.prime(pd & 16 != 0);
        } else if addr == 0x81 && self.timer1.tccrb & 6 != 6 {
            self.timer1.wave.prime(pd & 32 != 0);
        }
    }

    fn tick_peripherals_per_cycle(&mut self, n: u64) {
        if self.power.prr != 0 || self.coupled() || self.timer_pins() || self.serial_pins() {
            self.advance_gated(n, Clocks::active(self.stopped_modules()));
            return;
        }
        for _ in 0..n {
            self.timer0.tick();
            self.timer1.tick();
            self.timer2.tick();
            self.adc.tick();
            let adc_mv = self.adc.selected_channel_mv();
            self.ac.tick(self.adc.acme(), self.adc.aden(), adc_mv);
            if !self.spi.tick_idle() {
                self.advance_spi(1, true);
            }
            self.twi.tick(self.twi_bus.as_mut());
            self.eeprom.tick();
            if !self.usart0.tick_idle() {
                self.advance_usart(1);
            }
            self.wdt.tick();
        }
        self.flash_controller
            .advance(self.current_tick.0, &mut self.flash);
    }

    /// Bulk-advance independent peripherals between CPU accesses.
    #[inline(always)]
    fn advance_peripherals(&mut self, n: u64) {
        if self.power.prr != 0 || self.coupled() || self.serial_pins() {
            self.advance_gated(n, Clocks::active(self.stopped_modules()));
            return;
        }
        let control = self.timer0.tccrb | self.timer1.tccrb | self.timer2.tccrb;
        let outputs = self.timer0.tccra | self.timer1.tccra | self.timer2.tccra;
        if control & 7 == 0
            && outputs & 240 == 0
            && !self.timer2.asynchronous()
            && !self.timer0.wave.held
            && !self.timer2.held()
        {
            self.timer0.prescaler_count = self.timer0.prescaler_count.wrapping_add(n as u32);
            self.timer1.prescaler_count = self.timer1.prescaler_count.wrapping_add(n as u32);
            self.timer2.prescaler_count = self.timer2.prescaler_count.wrapping_add(n as u32);
        } else if self.timer_pins() {
            self.advance_gated(n, Clocks::active(self.stopped_modules()));
            return;
        } else {
            self.advance_counters(n);
        }
        if self.adc.tick_idle() {
            self.adc.idle(n);
        } else {
            self.adc.advance(n);
        }
        if !self.ac.stable_low() {
            let adc_mv = self.adc.selected_channel_mv();
            self.ac.advance(n, self.adc.acme(), self.adc.aden(), adc_mv);
        }
        if !self.spi.tick_idle() {
            self.advance_spi(n, true);
        }
        if !self.twi.tick_idle() {
            self.twi.advance(n, self.twi_bus.as_mut());
        }
        self.eeprom.advance(n);
        if !self.usart0.tick_idle() {
            self.advance_usart(n);
        }
        if !self.wdt.tick_idle() {
            self.wdt.advance(n);
        }
        self.flash_controller
            .advance(self.current_tick.0, &mut self.flash);
    }

    #[inline(never)]
    fn advance_counters(&mut self, n: u64) {
        self.timer0.advance(n);
        self.timer1.advance(n);
        self.timer2.advance(n);
    }

    /// Full state for differential tests, excluding bus I/O scratch and TWI bus model.
    #[doc(hidden)]
    pub fn debug_state_fingerprint(&self) -> String {
        format!(
            "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
            self.cpu,
            self.bus.debug_sram(),
            self.gpio,
            self.usart0,
            self.timer0,
            self.timer1,
            self.timer2,
            self.adc,
            self.ac,
            self.spi,
            self.twi,
            self.eeprom,
            self.extint,
            self.wdt,
            self.current_tick,
            self.halted,
            (&self.halt_reason, self.irq_inhibit, self.power)
        )
    }

    /// Check for pending interrupts and enter the handler if SREG.I is set.
    ///
    /// Uses vector-number-based priority: lowest vector number wins.
    /// This matches the ATmega328P hardware priority and scales to new peripherals
    /// without manual if-chain reordering.
    fn check_interrupts(&mut self) {
        if !self.cpu.flag(crate::cpu::state::SREG_I) || self.flash_controller.stalled() {
            return;
        }
        let Some((best_vec, best_timer_irq)) =
            self.priority_irq(Clocks::active(self.stopped_modules()))
        else {
            return;
        };
        if self
            .flash_controller
            .irq_masked(self.cpu.pc, self.current_tick.0)
        {
            return;
        }
        match interrupt::enter_interrupt(&mut self.cpu, &mut self.bus, &AvrBusCtx, best_vec) {
            Ok(cycles) => {
                self.cpu.pc += self.flash_controller.vector_base();
                match best_vec {
                    1..=2 => self.extint.clear_intf((best_vec - 1) as u8),
                    3..=5 => self.extint.clear_pcif((best_vec - 3) as usize),
                    6 => self.wdt.clear_irq(),
                    7..=9 => self.timer2.clear_irq(best_timer_irq.unwrap()),
                    10..=13 => self.timer1.clear_irq(best_timer_irq.unwrap()),
                    14..=16 => self.timer0.clear_irq(best_timer_irq.unwrap()),
                    17 => self.spi.clear_irq(),
                    21 => self.adc.clear_irq(),
                    23 => self.ac.clear_irq(),
                    18..=20 => self.usart0.enter_irq(best_vec),
                    22 | 24 | 25 => {}
                    _ => unreachable!(),
                }
                self.current_tick = Tick(self.current_tick.0 + cycles as u64);
            }
            Err(e) => {
                self.halted = true;
                self.halt_reason = Some(format!("IRQ entry bus error: {:?}", e));
            }
        }
    }

    /// Sample the live PINB/PINC/PIND values into the external interrupt
    /// controller so it can detect edges / pin-change events. Called every
    /// system cycle by `step_one` (timer/peripheral tick loop).
    #[inline(always)]
    fn observe_extint_pins(&mut self) {
        self.observe_serial();
        if self.twi.enabled() {
            self.gpio.portc.connect(self.twi.pins());
        }
        self.extint
            .sample(self.gpio.read_pins(), true, self.current_tick.0);
        if self.adc.source() != 0 {
            self.observe_trigger();
        }
    }

    /// Inject a received byte into USART0's RX buffer immediately.
    pub fn push_uart_rx(&mut self, byte: u8) {
        self.usart0.inject_rx(byte);
    }

    /// Inject a received byte that arrives after one full frame time at the
    /// configured baud rate (advanced in virtual time by `step_one`).
    ///
    /// This is the paced host path (WF-E): a bulk paste is delivered at the
    /// emulated line rate instead of landing in the 2-deep RX buffer all at
    /// once (which would drop all but the first two bytes).
    pub fn push_uart_rx_timed(&mut self, byte: u8) -> UartRxAccept {
        self.push_uart_rx_frame_timed(RxFrame::ok(byte))
    }

    pub fn push_uart_rx_error_timed(
        &mut self,
        byte: u8,
        error: mimop::fault::UartLineError,
    ) -> UartRxAccept {
        use mimop::fault::UartLineError;
        if error == UartLineError::Noise {
            return UartRxAccept::UnsupportedError;
        }
        // ATmega328P datasheet §20.7: UPE0 only reports a parity check when UPM enables it.
        let frame = RxFrame {
            byte: if error == UartLineError::Break {
                0
            } else {
                byte
            },
            bit9: false,
            frame_error: matches!(error, UartLineError::Framing | UartLineError::Break),
            parity_error: error == UartLineError::Parity && self.usart0.parity_enabled(),
        };
        self.push_uart_rx_frame_timed(frame)
    }

    fn push_uart_rx_frame_timed(&mut self, frame: RxFrame) -> UartRxAccept {
        match self.usart0.inject_rx_frame_after(frame) {
            RxEnqueue::Accepted => {
                self.observe_usart();
                UartRxAccept::Accepted { due_tick: None }
            }
            RxEnqueue::ReceiverDisabled => UartRxAccept::ReceiverDisabled,
            RxEnqueue::BaudUnconfigured => UartRxAccept::BaudUnconfigured,
            // The AVR wire model counts down per frame rather than tracking
            // absolute due ticks, so the earliest free slot is one frame
            // after the head — approximate it as "now + one frame".
            RxEnqueue::QueueFull => UartRxAccept::QueueFull {
                retry_tick: self.current_tick.0 + self.usart0.rx_frame_cycles(),
            },
        }
    }

    /// Pin USART0's paced RX arrival rate to `baud`, ignoring UBRR0/U2X0.
    ///
    /// `None` restores register-derived pacing. Intended for fixtures and
    /// deterministic replay; see [`AvrUsart::set_rx_baud_override`].
    pub fn set_uart_rx_baud_override(&mut self, baud: Option<u32>) {
        self.usart0.set_rx_baud_override(baud);
    }

    /// Peripheral-owned I/O as it would appear in a fresh bus mirror.
    /// Unowned registers remain in the bus backing store.
    fn peripheral_io_view(&self, addr: u32) -> Option<u8> {
        match addr {
            0x23 => Some(self.gpio.portb.read_pin()),
            0x24 => Some(self.gpio.portb.ddr()),
            0x25 => Some(self.gpio.portb.port()),
            0x26 => Some(self.gpio.portc.read_pin()),
            0x27 => Some(self.gpio.portc.ddr()),
            0x28 => Some(self.gpio.portc.port()),
            0x29 => Some(self.gpio.portd.read_pin()),
            0x2a => Some(self.gpio.portd.ddr()),
            0x2b => Some(self.gpio.portd.port()),
            0x5d => Some(self.cpu.sp as u8),
            0x5e => Some((self.cpu.sp >> 8) as u8),
            0x5f => Some(self.cpu.sreg),
            0x44..=0x48 | 0x35 | 0x6e => self.timer0.io_read(TimerBase::Timer0, addr),
            0x80..=0x82 | 0x84..=0x8b | 0x36 | 0x6f => self.timer1.io_read_raw(addr),
            0x43 | 0xb6 | 0xb0..=0xb4 | 0x37 | 0x70 => self.timer2.io_read(TimerBase::Timer2, addr),
            0xc0..=0xc2 | 0xc4..=0xc6 => self.usart0.io_read(addr),
            0xb8..=0xbd => self.twi.io_read_raw(addr),
            0x78..=0x7c | 0x7e => self.adc.io_read_raw(addr),
            0x50 | 0x7f => self.ac.io_read_raw(addr),
            0x53 => Some(self.power.smcr),
            0x61 => Some(self.power.clock.register(self.current_tick.0)),
            0x64 => Some(self.power.prr),
            0x55 => Some(self.mcucr()),
            0x57 => Some(self.flash_controller.csr()),
            0x3f..=0x42 => self.eeprom.io_read_raw(addr),
            0x3b..=0x3d | 0x68..=0x69 | 0x6b..=0x6d => self.extint.io_read_raw(addr),
            0x54 | 0x60 => self.wdt.io_read_raw(addr),
            0x4c..=0x4e => self.spi.io_read_raw(addr),
            _ => None,
        }
    }

    /// Give an instruction that reads PINx in its first clock what the synchronizer holds then.
    #[inline]
    fn show_synchronized_pins(&mut self, insn: DecodedInsn) {
        if matches!(
            insn,
            DecodedInsn::In { .. } | DecodedInsn::Sbic { .. } | DecodedInsn::Sbis { .. }
        ) {
            let [pinb, pinc, pind] = self.gpio.synchronized(self.current_tick.0);
            self.bus.io_write(0x23, pinb);
            self.bus.io_write(0x26, pinc);
            self.bus.io_write(0x29, pind);
        }
    }

    /// Snapshot live peripheral I/O before a slow instruction.
    fn sync_io_to_bus(&mut self) {
        self.bus.io_write(0x53, self.power.smcr);
        self.bus
            .io_write(0x61, self.power.clock.register(self.current_tick.0));
        self.bus.io_write(0x64, self.power.prr);
        self.timer1_tcnt_h_snap = (self.timer1.tcnt >> 8) as u8;
        self.timer1_icr_h_snap = (self.timer1.icr >> 8) as u8;
        self.spi_spsr_snap = self.spi.observable_status();
        self.adc_result_snap = self.adc.observable_result();
        for (addr, value) in [
            (0x23, self.gpio.portb.read_pin()),
            (0x24, self.gpio.portb.ddr()),
            (0x25, self.gpio.portb.port()),
            (0x26, self.gpio.portc.read_pin()),
            (0x27, self.gpio.portc.ddr()),
            (0x28, self.gpio.portc.port()),
            (0x29, self.gpio.portd.read_pin()),
            (0x2a, self.gpio.portd.ddr()),
            (0x2b, self.gpio.portd.port()),
            (0x5d, self.cpu.sp as u8),
            (0x5e, (self.cpu.sp >> 8) as u8),
            (0x5f, self.cpu.sreg),
        ] {
            self.bus.io_write(addr, value);
        }
        macro_rules! mirror {
            ($peripheral:expr, $method:ident, [$($addr:expr),* $(,)?]) => {
                $(self.bus.io_write($addr, $peripheral.$method($addr).expect("owned I/O address"));)*
            };
        }
        for addr in [0x35, 0x44, 0x45, 0x46, 0x47, 0x48, 0x6e] {
            self.bus
                .io_write(addr, self.timer0.io_read(TimerBase::Timer0, addr).unwrap());
        }
        mirror!(
            self.timer1,
            io_read_raw,
            [
                0x36, 0x6f, 0x80, 0x81, 0x82, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x8b
            ]
        );
        for addr in [0x43, 0xb6, 0x37, 0x70, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4] {
            self.bus
                .io_write(addr, self.timer2.io_read(TimerBase::Timer2, addr).unwrap());
        }
        mirror!(self.usart0, io_read, [0xc0, 0xc1, 0xc2, 0xc4, 0xc5, 0xc6]);
        mirror!(self.twi, io_read_raw, [0xb8, 0xb9, 0xba, 0xbb, 0xbc, 0xbd]);
        mirror!(self.adc, io_read_raw, [0x78, 0x79, 0x7a, 0x7b, 0x7c, 0x7e]);
        for addr in [0x50, 0x7f] {
            self.bus.io_write(addr, self.ac.io_read_raw(addr).unwrap());
        }
        self.bus.io_write(0x55, self.mcucr());
        self.bus.io_write(0x57, self.flash_controller.csr());
        mirror!(self.eeprom, io_read_raw, [0x3f, 0x40, 0x41, 0x42]);
        mirror!(
            self.extint,
            io_read_raw,
            [0x3b, 0x3c, 0x3d, 0x68, 0x69, 0x6b, 0x6c, 0x6d]
        );
        mirror!(self.wdt, io_read_raw, [0x54, 0x60]);
        mirror!(self.spi, io_read_raw, [0x4c, 0x4d, 0x4e]);
    }

    /// Side-effect-free live I/O byte, including bus-backed unowned registers.
    fn io_view(&self, addr: u32) -> u8 {
        self.peripheral_io_view(addr)
            .unwrap_or_else(|| self.bus.io_read(addr))
    }

    /// Sync bus I/O register writes back to GPIO/USART after execution.
    fn sync_bus_to_peripherals(&mut self, bulk: bool) {
        if self.power.prr != 0 {
            self.bus.discard_frozen_accesses(self.stopped_modules());
        }
        let io = *self.bus.io_regs();

        if self.bus.is_io_dirty(0x5D) {
            self.cpu.sp = (self.cpu.sp & 0xFF00) | io[0x3D] as u16;
        }
        if self.bus.is_io_dirty(0x5E) {
            self.cpu.sp = (self.cpu.sp & 0x00FF) | ((io[0x3E] as u16) << 8);
        }
        if self.bus.is_io_dirty(0x5F) {
            self.cpu.sreg = io[0x3F];
        }

        let before = self.gpio.read_pins();
        let mut written = (0x24..=0x2b).any(|addr| self.bus.is_io_dirty(addr));
        // Only PORT writes can change the released-pin pull-up cache.
        self.gpio.portb.set_ddr(io[0x04]);
        if self.bus.is_io_dirty(0x25) {
            self.gpio.portb.set_port(io[0x05]);
        }
        self.gpio.portc.set_ddr(io[0x07]);
        if self.bus.is_io_dirty(0x28) {
            self.gpio.portc.set_port(io[0x08]);
        }
        self.gpio.portd.set_ddr(io[0x0A]);
        if self.bus.is_io_dirty(0x2B) {
            self.gpio.portd.set_port(io[0x0B]);
        }

        // PINx writes bypass the I/O mirror. The bus stores their write mask
        // separately so write-1-to-toggle affects exactly the written bits.
        for (i, port) in [
            &mut self.gpio.portb,
            &mut self.gpio.portc,
            &mut self.gpio.portd,
        ]
        .iter_mut()
        .enumerate()
        {
            let (dirty, toggle) = self.bus.pinx_toggle(i);
            if dirty {
                port.set_port(port.port() ^ toggle);
                written = true;
            }
        }
        if written {
            self.gpio.note_write(before, self.current_tick.0);
        }

        let mut usart = false;
        for addr in [0xC0, 0xC1, 0xC2, 0xC4, 0xC5, 0xC6] {
            if self.bus.is_io_dirty(addr) {
                self.usart0.io_write(addr, io[addr as usize - 0x20]);
                usart = true;
            }
        }
        if usart {
            self.observe_usart();
        }

        if self.bus.udr0_was_read() {
            self.usart0.consume_rx();
        }

        for addr in [0x45, 0x81] {
            if self.bus.is_io_dirty(addr) {
                self.select_external_clock(addr, io[(addr - 32) as usize]);
            }
        }
        for addr in [0x44u32, 0x45, 0x46, 0x47, 0x48, 0x35, 0x6E] {
            if self.bus.is_io_dirty(addr) {
                self.timer0
                    .io_write(TimerBase::Timer0, addr, io[(addr - 0x20) as usize]);
            }
        }

        // Timer1: handle TEMP latch from low-byte reads.
        // On AVR, reading a 16-bit timer low byte latches the high byte into TEMP.
        // We detect the read via bus tracking and use the pre-execution snapshot
        // so timer ticks between execution and sync don't affect the latched value.
        // Processed before dirty writes so a high-byte write in the same instruction
        // (which also sets TEMP) takes precedence.
        if self.bus.timer1_low_was_read(0) {
            self.timer1.set_temp(self.timer1_tcnt_h_snap);
        }
        if self.bus.timer1_low_was_read(1) {
            self.timer1.set_temp(self.timer1_icr_h_snap);
        }

        for addr in [
            0x80u32, 0x81, 0x82, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x8B, 0x36, 0x6F,
        ] {
            if self.bus.is_io_dirty(addr) {
                self.timer1.io_write(addr, io[(addr - 0x20) as usize]);
            }
        }

        for addr in [0x43u32, 0xb6, 0xB0, 0xB1, 0xB2, 0xB3, 0xB4, 0x37, 0x70] {
            if self.bus.is_io_dirty(addr) {
                self.timer2
                    .io_write(TimerBase::Timer2, addr, io[(addr - 0x20) as usize]);
            }
        }

        if self.bus.is_io_dirty(0x43) {
            let v = io[0x23];
            if v & 1 != 0 {
                self.timer0.prescaler_count = 0;
                self.timer1.prescaler_count = 0;
            }
            self.timer0.wave.held = v & 129 == 129;
            self.timer1.wave.held = v & 129 == 129;
        }
        if self.timer_pins() || self.gpio.portb.override_mask | self.gpio.portd.override_mask != 0 {
            self.refresh_oc();
        }
        // ADC: drive the atomic-read latch from ADCL/ADCH reads.
        // Reading ADCL arms the latch; reading ADCH releases it. Done before
        // dirty writes so a write in the same instruction sees the updated state.
        // The latch is armed from the pre-execution snapshot (the value the CPU
        // actually read for ADCL), not the possibly-newer live result, so a
        // conversion completing during this step's ticks cannot mix the low byte
        // (old conversion) with a later ADCH read of a new conversion.
        if self.bus.adc_result_was_read(0) {
            self.adc.arm_read_latch(self.adc_result_snap); // ADCL: arm latch
        }
        if self.bus.adc_result_was_read(1) {
            self.adc.release_read_latch(); // ADCH: release latch
        }

        for addr in [0x7Au32, 0x7B, 0x7C, 0x7E] {
            if self.bus.is_io_dirty(addr) {
                self.adc.io_write(addr, io[(addr - 0x20) as usize]);
            }
        }

        // Analog Comparator: forward dirty ACSR/DIDR1 writes. ACSR writes
        // honor ACO read-only and ACI write-1-to-clear semantics inside
        // AvrAnalogComparator::io_write.
        for addr in [0x50u32, 0x7F] {
            if self.bus.is_io_dirty(addr) {
                self.ac.io_write(addr, io[(addr - 0x20) as usize]);
            }
        }
        if self.bus.is_io_dirty(0x7e) || self.bus.is_io_dirty(0x7f) {
            self.refresh_digital_inputs();
        }

        // SPI: drive the SPIF/WCOL clear sequence from register reads.
        // Reading SPSR (with SPIF/WCOL set) arms the clear; a subsequent SPDR
        // access completes it. Done before dirty writes so a write in the same
        // instruction sees the post-clear state. The arm decision uses the
        // pre-execution SPSR snapshot (the value the CPU actually read), not the
        // possibly-newer live SPSR, so a transfer completing during this step's
        // ticks cannot have a following SPDR access clear its freshly-set SPIF.
        if self.bus.spi_reg_was_read(0) {
            self.spi.arm_clear_latch(self.spi_spsr_snap); // SPSR read: arm clear
        }
        if self.bus.spi_reg_was_read(1) {
            self.spi.io_read(0x4E); // SPDR read: complete pending clear
        }

        // SPI: forward dirty register writes. An SPDR write in master mode
        // starts a transfer (or sets WCOL if one is already in progress).
        for addr in [0x4Cu32, 0x4D, 0x4E] {
            if self.bus.is_io_dirty(addr) {
                self.spi.io_write(addr, io[(addr - 0x20) as usize]);
                self.gpio.portb.connect(self.spi.pins());
            }
        }

        if self.bus.is_io_dirty(0x53) {
            self.power.smcr = io[0x33] & 15;
        }
        if self.bus.is_io_dirty(0x61) {
            self.write_clkpr(io[0x41]);
        }
        if self.bus.is_io_dirty(0x66) {
            self.write_osccal(io[0x46]);
        }
        if self.bus.is_io_dirty(0x64) {
            self.power.prr = io[0x44] & 0xef;
            self.adc.set_powered(self.power.prr & 1 == 0);
        }
        if self.bus.is_io_dirty(0x55) {
            self.power.write_bod(io[0x35], self.current_tick.0);
            self.gpio.set_pull_ups_off(io[0x35] & 0x10 != 0);
        }
        if self.bus.is_io_dirty(0x55)
            && self
                .flash_controller
                .write_mcucr(io[0x35], self.current_tick.0)
        {
            self.irq_inhibit = true;
        }
        // §§8.6, 27.8.8: the two programming interfaces exclude each other.
        if self.bus.is_io_dirty(0x57) && !self.eeprom.is_busy() {
            self.flash_controller.arm(io[0x37], self.current_tick.0);
        }
        // EEPROM: forward dirty register writes. Order EEDR/EEAR before EECR
        // so an EECR write that starts a program cycle latches the freshly
        // written address/data (only one I/O register is written per AVR
        // instruction, but the ordering is kept for safety).
        for addr in [0x40u32, 0x41, 0x42, 0x3F] {
            if self.bus.is_io_dirty(addr) {
                let mut value = io[(addr - 0x20) as usize];
                if addr == 0x3f && self.flash_controller.enabled() {
                    value &= !2;
                }
                let busy = self.eeprom.is_busy();
                self.eeprom.io_write(addr, value);
                if !busy && self.eeprom.is_busy() {
                    self.flash_controller.clear_buffer();
                }
            }
        }
        // If the EECR write performed an EERE-driven cell read, the AVR halts
        // the CPU for 4 system clocks while the cell is sensed. Drain that
        // stall into virtual time and let every peripheral (including the
        // EEPROM's own EEMPE window) tick through those cycles.
        let ee_stall = self.eeprom.take_pending_cpu_stall_cycles() as u64;
        if ee_stall > 0 {
            self.current_tick = Tick(self.current_tick.0 + ee_stall);
            if bulk {
                self.advance_peripherals(ee_stall);
            } else {
                self.tick_peripherals_per_cycle(ee_stall);
            }
            self.observe_extint_pins();
        }

        // External / pin-change interrupt registers. Forward dirty writes so
        // EIFR/PCIFR write-1-to-clear, EIMSK/PCICR mask updates, and EICRA/
        // PCMSKx mode changes take effect. Done before per-cycle observation
        // (which happens in the timer/peripheral tick loop) so a write in the
        // same instruction is honoured immediately.
        for addr in [0x3Bu32, 0x3C, 0x3D, 0x68, 0x69, 0x6B, 0x6C, 0x6D] {
            if self.bus.is_io_dirty(addr) {
                self.extint.io_write(addr, io[(addr - 0x20) as usize]);
            }
        }

        // TWI: forward dirty register writes. TWDR is forwarded before TWCR so
        // that an address/data byte loaded in the same step is in place before a
        // TWCR write clears TWINT and dispatches the transmit. (On AVR only one
        // I/O register is written per instruction, but the ordering is kept for
        // safety.)
        for addr in [0xB8u32, 0xB9, 0xBA, 0xBB, 0xBD, 0xBC] {
            if self.bus.is_io_dirty(addr) {
                self.silicon.twi_write(
                    addr,
                    io[(addr - 0x20) as usize],
                    self.twi.status(),
                    self.current_tick.0,
                    self.sys_clk_hz(),
                );
                self.twi.io_write(addr, io[(addr - 0x20) as usize]);
                self.gpio.portc.connect(self.twi.pins());
            }
        }

        for addr in [0x54u32, 0x60] {
            if self.bus.is_io_dirty(addr) {
                self.wdt.io_write(addr, io[(addr - 0x20) as usize]);
            }
        }

        // WDR instruction: the executor sets cpu.wdr_pending; forward the
        // event to the watchdog peripheral and clear the one-shot flag.
        if self.cpu.wdr_pending {
            self.wdt.wdr_reset();
            self.cpu.wdr_pending = false;
        }
    }

    /// Watchdog system reset: the full warm reset with MCUSR.WDRF latched.
    pub fn wdt_system_reset(&mut self) {
        self.reset_with_cause(crate::reset::AvrResetCause::Watchdog);
    }

    /// Load an AVR ELF binary. Parses ELF segments and writes them into flash.
    /// Returns (segments_loaded, bytes_loaded).
    pub fn load_elf(&mut self, elf_data: &[u8]) -> Result<(usize, usize), String> {
        use object::LittleEndian;
        use object::read::elf::{ElfFile32, FileHeader};

        let elf = ElfFile32::<LittleEndian>::parse(elf_data)
            .map_err(|e| format!("ELF parse error: {}", e))?;

        let header = elf.elf_header();
        let endian = LittleEndian;

        let machine = header.e_machine.get(endian);
        if machine != object::elf::EM_AVR {
            return Err(format!(
                "ELF architecture mismatch: expected EM_AVR (0x53), got 0x{:X}",
                machine
            ));
        }

        let segments = header
            .program_headers(endian, elf_data)
            .map_err(|e| format!("ELF program headers: {}", e))?;

        let mut loaded_segments = 0;
        let mut loaded_bytes = 0;

        for phdr in segments {
            if phdr.p_type.get(endian) != object::elf::PT_LOAD {
                continue;
            }
            let file_offset = phdr.p_offset.get(endian) as usize;
            let file_size = phdr.p_filesz.get(endian) as usize;
            let paddr = phdr.p_paddr.get(endian) as usize;

            if file_size == 0 {
                continue;
            }

            let seg_data = elf_data
                .get(file_offset..file_offset + file_size)
                .ok_or_else(|| "ELF segment extends beyond file".to_string())?;

            self.load_flash(paddr, seg_data);
            loaded_segments += 1;
            loaded_bytes += file_size;
        }

        self.cpu.pc = self.flash_controller.reset_pc();

        Ok((loaded_segments, loaded_bytes))
    }

    /// Load raw binary data into flash at the given byte address.
    /// Silently truncates if data extends beyond flash. Does nothing if addr >= flash size.
    pub fn load_flash(&mut self, addr: usize, data: &[u8]) {
        if self.current_tick.0 == 0 {
            self.init_clock(self.sys_clk_hz(), false);
        }
        if addr >= self.flash.len() {
            return;
        }
        let end = (addr + data.len()).min(self.flash.len());
        self.flash[addr..end].copy_from_slice(&data[..end - addr]);
    }

    pub fn waiting_external(&self) -> bool {
        self.sleep_mode().is_some() && self.next_sleep_deadline().is_none()
    }

    pub fn debug_summary(&self) -> String {
        format!(
            "PC=0x{:04X} SP=0x{:04X} SREG={:08b} R0={:02X} R16={:02X} R24={:02X} R26={:02X} R30={:02X} tick={} sleep={:?} wake_vector={:?} next_sleep_tick={:?}",
            self.cpu.pc,
            self.cpu.sp,
            self.cpu.sreg,
            self.cpu.r[0],
            self.cpu.r[16],
            self.cpu.r[24],
            self.cpu.r[26],
            self.cpu.r[30],
            self.current_tick.0,
            self.sleep_mode(),
            self.wake_vector(),
            self.next_sleep_deadline()
        )
    }

    /// Read `width` bytes from the live ATmega328P data-memory view
    /// (little-endian) for assertions. Register-file and CPU I/O values come
    /// from the CPU; peripheral I/O comes from a side-effect-free view;
    /// unowned I/O and SRAM come from the bus. Program flash is not
    /// accessible via this API (Harvard
    /// architecture — the flash lives in a separate address space).
    /// Returns `None` if any byte is unmapped, if `addr` exceeds the
    /// 32-bit address space, or if `addr + width` wraps around it.
    ///
    /// Note: this is stricter than `Rp2040System::read_memory_u64`,
    /// which inherits wrapping semantics from `DebugTarget::read_memory`
    /// for byte-level overflow. AVR rejects such reads outright because
    /// the data memory map is small enough (≤ 0x0900) that anything near
    /// 0xFFFF_FFFF is unambiguously a user error.
    pub fn read_memory_u64(&self, addr: u64, width: mimop::assert_dsl::MemWidth) -> Option<u64> {
        if addr > u32::MAX as u64 {
            return None;
        }
        let start = addr as u32;
        let n = width.byte_count();
        let mut buf = [0u8; 8];
        for i in 0..n {
            let byte_addr = start.checked_add(i)?;
            buf[i as usize] = match byte_addr {
                0x00..=0x1f => self.cpu.r[byte_addr as usize],
                0x20..=0xff => self.io_view(byte_addr),
                _ => self.bus.peek_u8(byte_addr)?,
            };
        }
        Some(u64::from_le_bytes(buf))
    }
}

impl mimop::debug::DebugMachine for Atmega328pSystem {
    fn now(&self) -> Tick {
        self.current_tick
    }
    fn reg(&self, c: u8, r: u16) -> Option<u32> {
        if c != 0 {
            return None;
        }
        Some(match r {
            0..=31 => self.cpu.r[r as usize].into(),
            32 => self.cpu.sreg.into(),
            33 => self.cpu.sp.into(),
            34 => self.cpu.pc * 2,
            _ => return None,
        })
    }
    fn put(&mut self, c: u8, r: u16, v: u32) -> bool {
        if c != 0 {
            return false;
        }
        match r {
            0..=31 => self.cpu.r[r as usize] = v as u8,
            32 => self.cpu.sreg = v as u8,
            33 => self.cpu.sp = v as u16,
            34 if v & 1 == 0 => self.cpu.pc = v / 2,
            _ => return false,
        }
        true
    }
    fn read(&self, a: u32, b: &mut [u8]) -> usize {
        for (i, x) in b.iter_mut().enumerate() {
            let Some(a) = a.checked_add(i as u32) else {
                return i;
            };
            *x = match a {
                0..=0x7fff => self.flash[a as usize],
                0x800000..=0x80001f => self.cpu.r[(a & 31) as usize],
                0x80005d => self.cpu.sp as u8,
                0x80005e => (self.cpu.sp >> 8) as u8,
                0x80005f => self.cpu.sreg,
                0x800020..=0x8000ff => self.io_view(a & 255),
                0x800100..=0x8008ff => self.bus.debug_sram()[(a - 0x800100) as usize],
                0x810000..=0x8103ff => self.eeprom.cell(a as u16),
                _ => return i,
            }
        }
        b.len()
    }
    fn patch(&mut self, a: u32, b: &[u8]) -> usize {
        use mimop::bus::BusAccessor;
        if a < 0x8000 && b.len() <= 0x8000 - a as usize {
            self.load_flash(a as usize, b);
            return b.len();
        }
        for (i, &v) in b.iter().enumerate() {
            let Some(a) = a.checked_add(i as u32) else {
                return i;
            };
            match a {
                0x800000..=0x80001f => self.cpu.r[(a & 31) as usize] = v,
                0x80005d => self.cpu.sp = self.cpu.sp & 0xff00 | u16::from(v),
                0x80005e => self.cpu.sp = self.cpu.sp & 255 | (u16::from(v) << 8),
                0x80005f => self.cpu.sreg = v,
                0x800100..=0x8008ff => {
                    if self.bus.write8(&AvrBusCtx, a - 0x800000, v).is_err() {
                        return i;
                    }
                }
                0x810000..=0x8103ff if !self.eeprom.is_busy() => self.eeprom.set_cell(a as u16, v),
                _ => return i,
            }
        }
        b.len()
    }
    fn access(&self, _: u8, raw: u32) -> Option<(u32, u32, bool)> {
        use DecodedInsn::*;
        let cpu = &self.cpu;
        let insn = decode::decode(raw as u16, (raw >> 16) as u16).insn;
        let addr = match insn {
            Lds { k, .. } | Sts { k, .. } => k,
            LdX { .. } | LdXInc { .. } | StX { .. } | StXInc { .. } => cpu.x_reg(),
            LdXDec { .. } | StXDec { .. } => cpu.x_reg().wrapping_sub(1),
            LdYInc { .. } | StYInc { .. } => cpu.y_reg(),
            LdYDec { .. } | StYDec { .. } => cpu.y_reg().wrapping_sub(1),
            LddY { q, .. } | StdY { q, .. } => cpu.y_reg().wrapping_add(q.into()),
            LdZInc { .. } | StZInc { .. } => cpu.z_reg(),
            LdZDec { .. } | StZDec { .. } => cpu.z_reg().wrapping_sub(1),
            LddZ { q, .. } | StdZ { q, .. } => cpu.z_reg().wrapping_add(q.into()),
            In { a, .. }
            | Out { a, .. }
            | Sbi { a, .. }
            | Cbi { a, .. }
            | Sbic { a, .. }
            | Sbis { a, .. } => 32 + u16::from(a),
            Pop { .. } | Ret | Reti => cpu.sp.wrapping_add(1),
            Push { .. } => cpu.sp,
            Call { .. } | Rcall { .. } | Icall => cpu.sp.wrapping_sub(1),
            _ => return None,
        };
        let write = matches!(
            insn,
            Sts { .. }
                | StX { .. }
                | StXInc { .. }
                | StXDec { .. }
                | StYInc { .. }
                | StYDec { .. }
                | StdY { .. }
                | StZInc { .. }
                | StZDec { .. }
                | StdZ { .. }
                | Out { .. }
                | Sbi { .. }
                | Cbi { .. }
                | Push { .. }
                | Call { .. }
                | Rcall { .. }
                | Icall
        );
        let pair = matches!(insn, Ret | Reti | Call { .. } | Rcall { .. } | Icall);
        Some((0x800000 + u32::from(addr), 1 + u32::from(pair), write))
    }
    fn execute(&mut self, _: u8) -> Result<(), String> {
        self.step_one()
            .map(|_| ())
            .ok_or_else(|| self.halt_reason().unwrap_or("CPU stopped").into())
    }
}
impl Default for Atmega328pSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl Atmega328pSystem {
    /// Capture architectural state at a public execution boundary.
    pub fn to_state(&self) -> Result<crate::state::Atmega328pState, mimop::state::StateError> {
        use mimop::state::StateError;
        let Self {
            silicon,
            cpu,
            flash,
            flash_controller,
            bus,
            decode_cache: _, // cache: cold DecodeCache::new() is safe
            gpio,
            usart0,
            timer0,
            timer1,
            timer2,
            adc,
            ac,
            spi,
            twi,
            wired,
            eeprom,
            extint,
            wdt,
            twi_bus: _, // host-side: default empty bus has no state
            custom_twi_bus,
            current_tick,
            halted,
            halt_reason,
            power,
            irq_inhibit,
            periph_lag,
            pin_edges: _,
            window_insns: _,       // diagnostic counter
            window_io_accesses: _, // diagnostic counter
            timer1_tcnt_h_snap,
            timer1_icr_h_snap,
            adc_result_snap,
            spi_spsr_snap,
        } = self;
        if *custom_twi_bus {
            return Err(StateError::Unsupported(
                "a custom TWI bus model is installed".into(),
            ));
        }
        if *periph_lag != 0 {
            return Err(StateError::InvalidState(
                "peripheral lag at save boundary".into(),
            ));
        }
        let mut bus = bus.clone();
        // The register shadow may lag fast instructions. Normalize the copy at
        // the public boundary; the next instruction refreshes it again.
        bus.reg_shadow = cpu.r;
        bus.clear_dirty();
        let mut state = crate::state::Atmega328pState {
            silicon: *silicon,
            cpu: cpu.clone(),
            flash: flash.clone(),
            flash_controller: flash_controller.clone(),
            bus,
            gpio: gpio.clone(),
            usart0: usart0.clone(),
            timer0: timer0.clone(),
            timer1: timer1.clone(),
            timer2: timer2.clone(),
            adc: adc.clone(),
            ac: ac.clone(),
            spi: spi.clone(),
            twi: twi.clone(),
            wired: wired.clone(),
            eeprom: eeprom.clone(),
            extint: extint.clone(),
            wdt: wdt.clone(),
            current_tick: *current_tick,
            halted: *halted,
            halt_reason: halt_reason.clone(),
            power: *power,
            irq_inhibit: *irq_inhibit,
            timer1_tcnt_h_snap: *timer1_tcnt_h_snap,
            timer1_icr_h_snap: *timer1_icr_h_snap,
            adc_result_snap: *adc_result_snap,
            spi_spsr_snap: *spi_spsr_snap,
        };
        let mut canonical = Self::from_state(state.clone())?;
        canonical.sync_io_to_bus();
        canonical.bus.clear_dirty();
        state.bus = canonical.bus;
        state.timer1_tcnt_h_snap = canonical.timer1_tcnt_h_snap;
        state.timer1_icr_h_snap = canonical.timer1_icr_h_snap;
        state.adc_result_snap = canonical.adc_result_snap;
        state.spi_spsr_snap = canonical.spi_spsr_snap;
        Ok(state)
    }

    /// Validate and rebuild an ATmega328P system.
    pub fn from_state(
        state: crate::state::Atmega328pState,
    ) -> Result<Self, mimop::state::StateError> {
        use mimop::state::StateError;
        let crate::state::Atmega328pState {
            silicon: _,
            cpu: _,
            flash: _,
            flash_controller: _,
            bus,
            gpio,
            usart0,
            timer0,
            timer1,
            timer2,
            adc,
            ac,
            spi,
            twi,
            wired: _,
            eeprom,
            extint,
            wdt,
            current_tick: _,
            halted: _,
            halt_reason: _,
            power: _,
            irq_inhibit: _,
            timer1_tcnt_h_snap: _,
            timer1_icr_h_snap: _,
            adc_result_snap: _,
            spi_spsr_snap: _,
        } = &state;
        macro_rules! check { ($($component:expr),+ $(,)?) => { $(mimop::state::RestoreState::validate_restored($component)?;)+ }; }
        check!(
            bus, gpio, usart0, timer0, timer1, timer2, adc, ac, spi, twi, eeprom, extint, wdt
        );
        if state.flash.len() != FLASH_SIZE {
            return Err(StateError::InvalidState("ATmega328P state geometry".into()));
        }
        let mut system = Self::new();
        let silicon = state.silicon;
        if crate::errata::REGISTRY.decode(&silicon.header()?).is_err()
            || state.adc.mux_erratum != silicon.set.has(crate::errata::ACME_MUX)
            || state.timer2.osc_erratum != silicon.set.has(crate::errata::OSC32K)
        {
            return Err(StateError::InvalidState(
                "ATmega328P errata mismatch".into(),
            ));
        }
        system.silicon = silicon;
        system.cpu = state.cpu;
        if !state.power.valid_at(state.current_tick.0) {
            return Err(StateError::InvalidState("ATmega328P sleep state".into()));
        }
        if !state.flash_controller.valid_at(state.current_tick.0) {
            return Err(StateError::InvalidState(
                "ATmega328P flash operation".into(),
            ));
        }
        system.flash_controller = state.flash_controller;
        system.flash = state.flash;
        system.bus = state.bus;
        system.gpio = state.gpio;
        system.usart0 = state.usart0;
        system.timer0.restore_registers_from(state.timer0);
        system.timer1 = state.timer1;
        system.timer2.restore_registers_from(state.timer2);
        system.adc = state.adc;
        system.ac = state.ac;
        system.spi = state.spi;
        system.twi = state.twi;
        system.wired = state.wired;
        system.eeprom = state.eeprom;
        system.extint = state.extint;
        system.wdt = state.wdt;
        system.current_tick = state.current_tick;
        system.halted = state.halted;
        system.halt_reason = state.halt_reason;
        system.power = state.power;
        system.power.paused = system.reset_remaining() != 0
            || system.power.supply.is_low()
            || system.sleep_mode().is_some();
        system.irq_inhibit = state.irq_inhibit;
        system.timer1_tcnt_h_snap = state.timer1_tcnt_h_snap;
        system.timer1_icr_h_snap = state.timer1_icr_h_snap;
        system.adc_result_snap = state.adc_result_snap;
        system.spi_spsr_snap = state.spi_spsr_snap;
        macro_rules! rebuild { ($($component:expr),+ $(,)?) => { $(mimop::state::RestoreState::rebuild_caches($component);)+ }; }
        rebuild!(
            &mut system.bus,
            &mut system.gpio,
            &mut system.usart0,
            &mut system.timer0,
            &mut system.timer1,
            &mut system.timer2,
            &mut system.adc,
            &mut system.ac,
            &mut system.spi,
            &mut system.twi,
            &mut system.eeprom,
            &mut system.extint,
            &mut system.wdt
        );
        Ok(system)
    }

    pub fn fork(&self) -> Result<Self, mimop::state::StateError> {
        Self::from_state(self.to_state()?)
    }
}

impl mimop::state::SaveState for Atmega328pSystem {
    fn save_state_with(
        &self,
        codec: mimop::state::StateCodec,
    ) -> Result<Vec<u8>, mimop::state::StateError> {
        mimop::state::encode_state_with(
            mimop::state::StateMeta {
                id: "mimop-atmega328p",
                variant: &self.silicon.header()?,
                schema_version: crate::state::ATMEGA328P_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &self.to_state()?,
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), mimop::state::StateError> {
        use mimop::state::{StateError, decode_state};
        if self.custom_twi_bus {
            return Err(StateError::Unsupported(
                "a custom TWI bus model is installed".into(),
            ));
        }
        let (header, state) = decode_state(
            bytes,
            "mimop-atmega328p",
            crate::state::ATMEGA328P_STATE_SCHEMA_VERSION,
        )?;
        let restored = Self::from_state(state)?;
        if header.variant != restored.silicon.header()? {
            return Err(StateError::InvalidState("variant header mismatch".into()));
        }
        *self = restored;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_handles_flash_tail_lengths() {
        let w1 = 0xEF0Fu16;
        let w2 = 0x1234u16;
        let bytes = [w1 as u8, (w1 >> 8) as u8, w2 as u8, (w2 >> 8) as u8, 0xAA];
        for n in 0..=bytes.len() {
            let flash = bytes[..n].to_vec();
            let expected = match n {
                0 | 1 => None,
                2 | 3 => Some(u32::from(w1)),
                _ => Some(u32::from(w1) | (u32::from(w2) << 16)),
            };
            assert_eq!(Atmega328pSystem::fetch(&flash, 0), expected, "len {n}");
        }
    }

    #[test]
    fn fetch_reads_both_words_at_nonzero_pc() {
        let flash = [0xAAu8, 0xBB, 0x0F, 0xEF, 0x34, 0x12].to_vec();
        assert_eq!(
            Atmega328pSystem::fetch(&flash, 1),
            Some(u32::from(0xEF0Fu16) | (u32::from(0x1234u16) << 16))
        );
    }

    #[test]
    fn fetch_huge_pc_returns_none_without_panic() {
        let flash = vec![0u8; FLASH_SIZE];
        assert_eq!(Atmega328pSystem::fetch(&flash, u32::MAX as usize), None);
    }

    #[test]
    fn window_io_table_matches_access_contract() {
        use mimop::bus::BusAccessor;
        let mut sys = Atmega328pSystem::new();
        for addr in 0x20..=0xff {
            let readable = matches!(addr, 0x23..=0x2b | 0x35..=0x37 | 0x3e |
                0x44..=0x48 | 0x4a..=0x4b | 0x6e..=0x70 | 0x78..=0x7c | 0x7e |
                0x80..=0x82 | 0xb0..=0xb4 | 0xc0..=0xc2 | 0xc4..=0xc6);
            let writable =
                readable && !matches!(addr, 0x23 | 0x26 | 0x29 | 0x78 | 0x79 | 0xc0 | 0xc4 | 0xc5);
            for kind in [AccessKind::Write, AccessKind::Rmw] {
                assert_eq!(WindowIo::at(addr, kind).is_some(), writable);
            }
            let read = WindowIo::at(addr, AccessKind::Read);
            assert_eq!(read.is_some(), readable);
            if let Some(io) = read {
                let bus = &mut sys.bus;
                bus.clear_dirty();
                bus.read8(&AvrBusCtx, io.addr).unwrap();
                let tracked = bus.udr0_was_read()
                    || (0..2).any(|i| {
                        bus.spi_reg_was_read(i)
                            || bus.adc_result_was_read(i)
                            || bus.timer1_low_was_read(i)
                    });
                assert_eq!(io.has_effect(), tracked, "{addr:#x}");
                assert_eq!(
                    sys.peripheral_io_view(io.addr).is_none(),
                    matches!(addr, 0x3e | 0x4a | 0x4b)
                );
            }
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(32))]
        #[test]
        fn mirror_matches_live_peripheral_view(seed in proptest::prelude::any::<u64>()) {
            let mut sys = Atmega328pSystem::new();
            let mut x = seed;
            let mut next = || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 };
            sys.cpu.sp = u16::from_le_bytes([next(), next()]);
            sys.cpu.sreg = next();
            for port in [&mut sys.gpio.portb, &mut sys.gpio.portc, &mut sys.gpio.portd] {
                port.set_ddr(next()); port.set_port(next()); port.set_pin_input(next());
            }
            for &addr in PERIPHERAL_IO_ADDRS {
                let value = next();
                sys.timer0.io_write(TimerBase::Timer0, addr, value);
                sys.timer1.io_write(addr, value);
                sys.timer2.io_write(TimerBase::Timer2, addr, value);
                sys.usart0.io_write(addr, value);
                sys.twi.io_write(addr, value);
                sys.adc.io_write(addr, value);
                sys.ac.io_write(addr, value);
                sys.eeprom.io_write(addr, value);
                sys.extint.io_write(addr, value);
                sys.wdt.io_write(addr, value);
                sys.spi.io_write(addr, value);
            }
            sys.sync_io_to_bus();
            for &addr in PERIPHERAL_IO_ADDRS {
                proptest::prop_assert_eq!(sys.bus.io_read(addr), sys.peripheral_io_view(addr).unwrap(), "address {:#x}", addr);
            }
        }

        #[test]
        fn peripheral_next_event_lower_bounds(seed in proptest::prelude::any::<u64>()) {
            let mut usart = AvrUsart::new();
            usart.io_write(0xc1, 1 << 4 | 1 << 7);
            usart.io_write(0xc4, (seed as u8) & 7);
            usart.inject_rx_after_frame(seed as u8);
            let status = usart.io_read(0xc0).unwrap() & 0x9c;
            for _ in 0..usart.next_event_in().saturating_sub(1).min(128) {
                usart.tick();
                proptest::prop_assert_eq!(usart.io_read(0xc0).unwrap() & 0x9c, status);
                proptest::prop_assert!(!usart.rx_irq_pending());
            }

            let mut adc = AvrAdc::new();
            adc.io_write(0x7a, 0xc7 | (((seed as u8) & 1) << 5));
            let flags = adc.io_read_raw(0x7a).unwrap() & 0x10;
            for _ in 0..adc.next_event_in().saturating_sub(1).min(128) {
                adc.tick();
                proptest::prop_assert_eq!(adc.io_read_raw(0x7a).unwrap() & 0x10, flags);
                proptest::prop_assert!(!adc.pending_irq());
            }

            let mut spi = AvrSpi::new();
            spi.io_write(0x4c, 0xd0 | (seed as u8 & 3));
            spi.io_write(0x4e, seed as u8);
            let flags = spi.io_read_raw(0x4d).unwrap() & 0xc0;
            for _ in 0..spi.next_event_in().saturating_sub(1).min(128) {
                spi.tick();
                proptest::prop_assert_eq!(spi.io_read_raw(0x4d).unwrap() & 0xc0, flags);
                proptest::prop_assert!(!spi.pending_irq());
            }

            let mut twi = AvrTwi::new();
            twi.io_write(0xb8, seed as u8 & 7);
            twi.io_write(0xbc, 0xa5);
            let flags = twi.io_read_raw(0xbc).unwrap() & 0x80;
            let mut empty = EmptyBus;
            for _ in 0..twi.next_event_in().saturating_sub(1).min(128) {
                twi.tick(&mut empty);
                proptest::prop_assert_eq!(twi.io_read_raw(0xbc).unwrap() & 0x80, flags);
                proptest::prop_assert!(!twi.pending_irq());
            }

            let mut eeprom = AvrEeprom::new();
            eeprom.set_write_cycles(8 + (seed as u32 & 31));
            eeprom.io_write(0x3f, 0x04);
            eeprom.io_write(0x3f, 0x02 | 0x08);
            let flags = eeprom.io_read_raw(0x3f).unwrap() & 0x0a;
            for _ in 0..eeprom.next_event_in().saturating_sub(1).min(128) {
                eeprom.tick();
                proptest::prop_assert_eq!(eeprom.io_read_raw(0x3f).unwrap() & 0x0a, flags);
                proptest::prop_assert!(!eeprom.pending_irq());
            }

            let mut wdt = AvrWatchdog::new();
            wdt.set_timeout_cycles(0, 8 + (seed as u32 & 31));
            if seed & 1 == 0 {
                wdt.io_write(0x60, 0x40);
            } else {
                wdt.io_write(0x60, 0x18);
                wdt.io_write(0x60, 0x08);
            }
            let flags = wdt.io_read_raw(0x60).unwrap() & 0x80;
            for _ in 0..wdt.next_event_in().saturating_sub(1).min(128) {
                wdt.tick();
                proptest::prop_assert_eq!(wdt.io_read_raw(0x60).unwrap() & 0x80, flags);
                proptest::prop_assert!(!wdt.pending_irq());
                proptest::prop_assert!(!wdt.reset_pending());
            }
        }

        #[test]
        fn window_budget_precedes_reference_irq(seed in proptest::prelude::any::<u64>()) {
            let mut sys = Atmega328pSystem::new();
            sys.flash.fill(0);
            sys.cpu.sreg = 0x80;
            sys.gpio.portd.set_pin_input(0xff);
            sys.extint.prime_pins(sys.gpio.portb.read_pin(), sys.gpio.portc.read_pin(), sys.gpio.portd.read_pin());
            sys.timer0.io_write(TimerBase::Timer0, 0x46, seed as u8);
            sys.timer0.io_write(TimerBase::Timer0, 0x6e, 1);
            sys.timer0.io_write(TimerBase::Timer0, 0x45, 1);
            if seed & 1 != 0 {
                sys.usart0.io_write(0xc1, 0x90);
                sys.usart0.inject_rx_after_frame(seed as u8);
            }
            if seed & 2 != 0 {
                sys.adc.io_write(0x7a, 0xcf | (((seed as u8 >> 2) & 1) << 5));
            }
            if seed & 4 != 0 {
                sys.spi.io_write(0x4c, 0xd0);
                sys.spi.io_write(0x4e, seed as u8);
            }
            if seed & 8 != 0 {
                sys.twi.io_write(0xbc, 0xa5);
            }
            if seed & 16 != 0 {
                sys.eeprom.set_write_cycles(32);
                sys.eeprom.io_write(0x3f, 0x04);
                sys.eeprom.io_write(0x3f, 0x0a);
            }
            if seed & 32 != 0 {
                sys.wdt.set_timeout_cycles(0, 32);
                sys.wdt.io_write(0x60, 0x40);
            }
            let budget = sys.window_budget().min(128);
            let sp = sys.cpu.sp;
            while sys.current_tick.0 + MAX_INSN_CYCLES < budget {
                proptest::prop_assert!(!sys.any_pending_irq());
                sys.step_one_reference();
                proptest::prop_assert!(!sys.wdt.reset_pending());
                proptest::prop_assert_eq!(sys.cpu.sp, sp);
                proptest::prop_assert_eq!(u64::from(sys.cpu.pc), sys.current_tick.0);
                proptest::prop_assert!(!sys.any_pending_irq());
            }
        }
    }

    #[test]
    fn cpu_io_matches_sp_sreg_access_semantics() {
        let mut base = AvrCpuState::new();
        base.sp = 0xABCD;
        base.sreg = 0x5A;
        base.r[7] = 0x12;

        for (a, expected) in [(0x3du8, 0xCDu8), (0x3e, 0xAB), (0x3f, 0x5A)] {
            let mut cpu = base.clone();
            let result = Atmega328pSystem::cpu_io(&mut cpu, DecodedInsn::In { d: 7, a }).unwrap();
            assert_eq!(result.cycles, 1, "IN a={a:#x}");
            assert!(!result.skip_next, "IN a={a:#x}");
            assert_eq!(cpu.r[7], expected, "IN a={a:#x}");
            assert_eq!(cpu.sp, base.sp, "IN a={a:#x} must not touch SP");
            assert_eq!(cpu.sreg, base.sreg, "IN a={a:#x} must not touch SREG");
        }

        for (a, expected_sp, expected_sreg) in [
            (0x3du8, 0xAB34u16, 0x5Au8),
            (0x3e, 0x34CD, 0x5A),
            (0x3f, 0xABCD, 0x34),
        ] {
            let mut cpu = base.clone();
            cpu.r[7] = 0x34;
            let result = Atmega328pSystem::cpu_io(&mut cpu, DecodedInsn::Out { a, r: 7 }).unwrap();
            assert_eq!(result.cycles, 1, "OUT a={a:#x}");
            assert!(!result.skip_next, "OUT a={a:#x}");
            assert_eq!(cpu.sp, expected_sp, "OUT a={a:#x}");
            assert_eq!(cpu.sreg, expected_sreg, "OUT a={a:#x}");
            assert_eq!(cpu.r[7], 0x34, "OUT must not touch the source register");
        }

        let mut cpu = base.clone();
        assert!(Atmega328pSystem::cpu_io(&mut cpu, DecodedInsn::In { d: 7, a: 0x3c }).is_none());
        assert!(Atmega328pSystem::cpu_io(&mut cpu, DecodedInsn::Out { a: 0x3c, r: 7 }).is_none());
        assert!(Atmega328pSystem::cpu_io(&mut cpu, DecodedInsn::Nop).is_none());
        assert_eq!(cpu, base);
    }

    #[test]
    fn fast_eligible_instruction_fits_window_guard() {
        let mut sys = Atmega328pSystem::new();
        for word in u16::MIN..=u16::MAX {
            sys.cpu = AvrCpuState::new();
            sys.cpu.sp = 0x8ff;
            sys.cpu.set_x_reg(0x120);
            sys.cpu.set_y_reg(0x120);
            sys.cpu.set_z_reg(0x120);
            sys.cpu.pc = 2;
            let packed = u32::from(word) | (u32::from(0x0120u16) << 16);
            let entry = sys.decode_cache.get(0, packed);
            if !decode_cache::eligible(entry.class, entry.decoded.insn, &sys.cpu) {
                continue;
            }
            let result = Atmega328pSystem::fast_execute(
                &mut sys.cpu,
                &mut sys.bus,
                &sys.flash,
                entry.decoded.insn,
            )
            .unwrap();
            let total = u64::from(result.cycles) + if result.skip_next { 2 } else { 0 };
            assert!(
                total <= MAX_INSN_CYCLES,
                "opcode {word:#06x}: {total} cycles"
            );
        }
    }

    #[test]
    fn window_budget_excludes_all_earlier_timer_events() {
        for counter in [0u8, 1, 127, 250, 254, 255] {
            for prescale in [1u8, 2, 3] {
                let mut sys = Atmega328pSystem::new();
                sys.flash.fill(0);
                sys.timer0.tccrb = prescale;
                sys.timer0.tcnt = counter;
                sys.timer0.timsk = 1;
                sys.extint.prime_pins(
                    sys.gpio.portb.read_pin(),
                    sys.gpio.portc.read_pin(),
                    sys.gpio.portd.read_pin(),
                );
                let budget = sys.window_budget();
                assert!(budget > 0);
                while sys.current_tick.0.saturating_add(MAX_INSN_CYCLES) < budget {
                    sys.step_one_reference().unwrap();
                    assert!(sys.timer0.pending_irq().is_none());
                    assert!(!sys.wdt.reset_pending());
                    assert!(!sys.any_pending_irq());
                }
            }
        }
    }

    #[test]
    fn empty_flash_halts() {
        let mut sys = Atmega328pSystem::new();
        sys.step_one();
        assert!(sys.is_halted());
        assert_eq!(sys.current_tick.0, 0);
    }

    // DS40002061B §27.3.1. SPM is disabled throughout the application section.
    #[test]
    fn application_spm_cannot_program() {
        let mut sys = Atmega328pSystem::new();
        sys.load_flash(0, &0x95e8u16.to_le_bytes());
        sys.step_one();
        assert!(!sys.is_halted());
        assert_eq!(sys.cpu.pc, 1);
        assert!(!sys.flash_controller.busy());
    }
    #[test]
    fn unmodelled_instructions_halt_with_a_reason() {
        type Run = fn(&mut Atmega328pSystem);
        let runs: [Run; 3] = [
            |sys| while sys.step_one().is_some() {},
            |sys| while sys.step_one_reference().is_some() {},
            |sys| sys.run_until(Tick(1000)),
        ];
        for (opcode, name) in [(0x95F8u16, "SPM"), (0x0001, "opcode 0x0001")] {
            for run in runs {
                let mut sys = Atmega328pSystem::new();
                sys.load_flash(0, &[0, 0]);
                sys.load_flash(2, &opcode.to_le_bytes());
                run(&mut sys);
                assert_eq!(
                    sys.halt_reason(),
                    Some(format!("unsupported: {name} at byte address 0x0002").as_str())
                );
                assert_eq!((sys.cpu.pc, sys.current_tick), (1, Tick(1)));
            }
        }
    }

    #[test]
    fn ldi_and_out() {
        let mut sys = Atmega328pSystem::new();
        sys.load_flash(0, &0xEF0Fu16.to_le_bytes()); // LDI R16, 0xFF
        sys.load_flash(2, &0xB90Au16.to_le_bytes()); // OUT 0x0A, R16 (DDRD)

        sys.step_one(); // LDI
        assert_eq!(sys.cpu.r[16], 0xFF);

        sys.step_one(); // OUT DDRD, R16
        assert_eq!(sys.gpio.portd.ddr(), 0xFF);
    }

    #[test]
    fn rjmp_loop() {
        let mut sys = Atmega328pSystem::new();
        sys.load_flash(0, &0xCFFFu16.to_le_bytes()); // RJMP -1 (jump to self)

        let initial_pc = sys.cpu.pc;
        sys.step_one();
        assert_eq!(sys.cpu.pc, initial_pc);
        assert!(!sys.is_halted());
    }

    #[test]
    fn uart_tx() {
        let mut sys = Atmega328pSystem::new();

        sys.load_flash(0, &0xE008u16.to_le_bytes()); // LDI R16, 0x08

        sys.load_flash(2, &0x9300u16.to_le_bytes()); // STS word1
        sys.load_flash(4, &0x00C1u16.to_le_bytes()); // STS word2 = 0xC1

        sys.load_flash(6, &0xE408u16.to_le_bytes()); // LDI R16, 0x48 ('H')

        sys.load_flash(8, &0x9300u16.to_le_bytes()); // STS word1
        sys.load_flash(10, &0x00C6u16.to_le_bytes()); // STS word2 = 0xC6

        for _ in 0..4 {
            sys.step_one();
        }
        sys.usart0.advance(160);

        let tx = sys.usart0.drain_tx();
        assert_eq!(tx, b"H");
    }

    #[test]
    fn sbi_pinb_toggles_only_target_bit() {
        let mut sys = Atmega328pSystem::new();
        // Set DDRB = 0xFF (all output), PORTB = 0xFF (all high)
        // Then SBI PINB, 5 should toggle ONLY bit 5. PB6 and PB7 hold the
        // crystal and read 0.
        //
        // LDI R16, 0xFF
        sys.load_flash(0, &0xEF0Fu16.to_le_bytes());
        // OUT DDRB(0x04), R16
        sys.load_flash(2, &0xB904u16.to_le_bytes());
        // OUT PORTB(0x05), R16
        sys.load_flash(4, &0xB905u16.to_le_bytes());
        // SBI PINB, 5 → 1001_1010_0001_1101 = 0x9A1D
        // SBI A, b: 1001_1010_AAAA_Abbb, A=0x03 (PINB I/O addr), b=5
        // A=0x03: AAAA_A = 00011, b=5: bbb = 101
        // 1001_1010_0001_1101 = 0x9A1D
        sys.load_flash(6, &0x9A1Du16.to_le_bytes());
        // RJMP -1
        sys.load_flash(8, &0xCFFFu16.to_le_bytes());

        for _ in 0..4 {
            sys.step_one();
        }

        assert_eq!(
            sys.gpio.portb.port(),
            0x1F,
            "SBI PINB,5 should toggle only bit 5, got PORTB=0x{:02X}",
            sys.gpio.portb.port()
        );
    }

    #[test]
    fn timer1_16bit_write_via_temp() {
        // Write OCR1AH=0x12 then OCR1AL=0x34 across two instructions.
        // Verifies TEMP is NOT clobbered between instructions.
        let mut sys = Atmega328pSystem::new();

        // LDI R16, 0x12
        sys.load_flash(0, &0xE102u16.to_le_bytes());
        // STS OCR1AH(0x89), R16
        sys.load_flash(2, &0x9300u16.to_le_bytes());
        sys.load_flash(4, &0x0089u16.to_le_bytes());
        // LDI R17, 0x34
        sys.load_flash(6, &0xE314u16.to_le_bytes());
        // STS OCR1AL(0x88), R17
        sys.load_flash(8, &0x9310u16.to_le_bytes());
        sys.load_flash(10, &0x0088u16.to_le_bytes());

        for _ in 0..4 {
            sys.step_one();
        }

        assert_eq!(
            sys.timer1.ocra, 0x1234,
            "OCR1A should be 0x1234, got 0x{:04X}",
            sys.timer1.ocra
        );
    }

    #[test]
    fn timer1_16bit_read_latches_tcnt_h() {
        // Set TCNT1=0xABCD, read TCNT1L then TCNT1H across two instructions.
        // TCNT1H should return the latched value from when TCNT1L was read.
        let mut sys = Atmega328pSystem::new();
        sys.timer1.tcnt = 0xABCD;
        // Timer stopped (CS=0) so TCNT won't change

        // LDS R18, TCNT1L(0x84)
        sys.load_flash(0, &0x9120u16.to_le_bytes());
        sys.load_flash(2, &0x0084u16.to_le_bytes());
        // LDS R19, TCNT1H(0x85)
        sys.load_flash(4, &0x9130u16.to_le_bytes());
        sys.load_flash(6, &0x0085u16.to_le_bytes());

        sys.step_one(); // LDS R18, TCNT1L
        assert_eq!(sys.cpu.r[18], 0xCD);

        sys.step_one(); // LDS R19, TCNT1H
        assert_eq!(
            sys.cpu.r[19], 0xAB,
            "TCNT1H should be latched 0xAB, got 0x{:02X}",
            sys.cpu.r[19]
        );
    }

    #[test]
    fn timer1_icr_read_latches_icr_h_not_tcnt_h() {
        // ICR1=0x5678, TCNT1=0x1234. Read ICR1L then ICR1H.
        // ICR1H should return 0x56 (from ICR1), not 0x12 (from TCNT1).
        let mut sys = Atmega328pSystem::new();
        sys.timer1.tcnt = 0x1234;
        sys.timer1.icr = 0x5678;

        // LDS R18, ICR1L(0x86)
        sys.load_flash(0, &0x9120u16.to_le_bytes());
        sys.load_flash(2, &0x0086u16.to_le_bytes());
        // LDS R19, ICR1H(0x87)
        sys.load_flash(4, &0x9130u16.to_le_bytes());
        sys.load_flash(6, &0x0087u16.to_le_bytes());

        sys.step_one(); // LDS R18, ICR1L
        assert_eq!(sys.cpu.r[18], 0x78);

        sys.step_one(); // LDS R19, ICR1H
        assert_eq!(
            sys.cpu.r[19], 0x56,
            "ICR1H should be latched 0x56, got 0x{:02X}",
            sys.cpu.r[19]
        );
    }

    /// Encode `STS k16, Rr` as (word1, word2). Rr in 0..32.
    fn encode_sts(addr: u16, rr: u8) -> (u16, u16) {
        // 1001_001r_rrrr_0000
        let word1 = 0x9200 | ((rr as u16) << 4);
        (word1, addr)
    }

    /// Encode `LDS Rd, k16` as (word1, word2).
    fn encode_lds(rd: u8, addr: u16) -> (u16, u16) {
        // 1001_000d_dddd_0000
        let word1 = 0x9000 | ((rd as u16) << 4);
        (word1, addr)
    }

    /// Encode `LDI Rd, K` (Rd in 16..32).
    fn encode_ldi(rd: u8, k: u8) -> u16 {
        let d = (rd - 16) as u16;
        0xE000 | ((k as u16 & 0xF0) << 4) | (d << 4) | (k as u16 & 0x0F)
    }

    #[test]
    fn adc_conversion_via_bus() {
        // Firmware: select ADC2, inject sample, start conversion, poll until done.
        let mut sys = Atmega328pSystem::new();
        sys.adc.set_channel_raw(2, 0x155); // 341 → ADCL=0x55, ADCH=0x01

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };

        // LDI R16, 0x02 ; ADMUX = MUX2 (right-adjusted)
        emit(&mut sys, &mut pc, encode_ldi(16, 0x02));
        let (w1, w2) = encode_sts(0x7C, 16); // STS ADMUX, R16
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, (ADEN|ADSC)|ADPS=7 = 0x80|0x40|0x07 = 0xC7
        emit(&mut sys, &mut pc, encode_ldi(16, 0xC7));
        let (w1, w2) = encode_sts(0x7A, 16); // STS ADCSRA, R16
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // RJMP -1 (spin)
        emit(&mut sys, &mut pc, 0xCFFF);

        // Run the setup instructions plus enough spin cycles for a /128 * 25 conversion.
        for _ in 0..4 {
            sys.step_one();
        }
        for _ in 0..(25 * 128 + 50) {
            sys.step_one();
        }

        assert!(
            sys.adc.io_read_raw(0x7A).unwrap() & (1 << 4) != 0,
            "ADIF should be set after conversion"
        );
        assert_eq!(sys.adc.io_read_raw(0x78), Some(0x55), "ADCL via bus");
        assert_eq!(sys.adc.io_read_raw(0x79), Some(0x01), "ADCH via bus");
    }

    #[test]
    fn adc_atomic_read_via_bus() {
        // Read ADCL then ADCH across two instructions; ADCH reflects the
        // sample latched when ADCL was read, even though no new conversion runs.
        let mut sys = Atmega328pSystem::new();
        // Pre-load a completed result: enable + run a conversion directly.
        sys.adc.set_channel_raw(0, 0x2AA); // ADCL=0xAA, ADCH=0x02
        sys.adc.io_write(0x7A, (1 << 7) | (1 << 6) | 7);
        for _ in 0..(26 * 128) {
            sys.adc.tick();
        }

        let mut pc = 0usize;
        // LDS R18, ADCL(0x78)
        let (w1, w2) = encode_lds(18, 0x78);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());
        pc += 4;
        // LDS R19, ADCH(0x79)
        let (w1, w2) = encode_lds(19, 0x79);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());

        sys.step_one(); // LDS R18, ADCL
        assert_eq!(sys.cpu.r[18], 0xAA, "ADCL read via bus");
        sys.step_one(); // LDS R19, ADCH
        assert_eq!(sys.cpu.r[19], 0x02, "ADCH read via bus (latched)");
    }

    #[test]
    fn adc_atomic_read_when_conversion_completes_mid_step() {
        // Regression: a conversion completing during the same step that reads
        // ADCL must not leak its high byte into a following ADCH read. The ADCL
        // read observes the pre-step (old) result; the atomic latch must be armed
        // from that same observed value, so ADCH returns the old conversion's
        // high byte, not the newly-completed one.
        let mut sys = Atmega328pSystem::new();

        // Conversion A → 0x100 (ADCL=0x00, ADCH=0x01). Run it to completion so
        // `result` holds A and no conversion is in progress.
        sys.adc.set_channel_raw(0, 0x100);
        sys.adc.io_write(0x7A, (1 << 7) | (1 << 6) | 7);
        for _ in 0..(26 * 128) {
            sys.adc.tick();
        }
        assert_eq!(sys.adc.observable_result(), 0x100, "A latched");
        assert!(!sys.adc.is_converting());

        // Arrange conversion B → 0x2FF (ADCL=0xFF, ADCH=0x02) to complete during
        // the 2-cycle LDS ADCL step. Start B, then tick it down so exactly 2
        // cycles remain (B completes inside the LDS ADCL ticks).
        sys.adc.set_channel_raw(0, 0x2FF);
        sys.adc.io_write(0x7A, (1 << 7) | (1 << 6) | 7);
        // B starts at the next rising edge of the ADC clock and takes 13 of them.
        for _ in 0..(64 + 13 * 128 - 2) {
            assert!(!sys.adc.tick(), "B not done yet");
        }
        assert!(
            sys.adc.is_converting(),
            "B still mid-conversion (2 cycles left)"
        );

        // Program: LDS R18, ADCL ; LDS R19, ADCH
        let mut pc = 0usize;
        let (w1, w2) = encode_lds(18, 0x78);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());
        pc += 4;
        let (w1, w2) = encode_lds(19, 0x79);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());

        sys.step_one(); // LDS R18, ADCL (B completes during this step's ticks)
        assert_eq!(sys.cpu.r[18], 0x00, "ADCL = old conversion A low byte");
        assert!(!sys.adc.is_converting(), "B completed during the step");

        sys.step_one(); // LDS R19, ADCH
        assert_eq!(
            sys.cpu.r[19], 0x01,
            "ADCH = old conversion A high byte (atomic), not new B (0x02)"
        );
    }

    #[test]
    fn adc_interrupt_fires() {
        // Configure ADIE, start a conversion, and verify the ADC_vect handler
        // (vector 21, word addr 0x2A) is entered when the conversion completes.
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.adc.set_channel_raw(0, 0x100);

        // Enable global interrupts via SEI (0x9478), then start ADC with ADIE.
        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, 0x9478); // SEI
        // LDI R16, ADEN|ADSC|ADIE|ADPS=7 = 0x80|0x40|0x08|0x07 = 0xCF
        emit(&mut sys, &mut pc, encode_ldi(16, 0xCF));
        let (w1, w2) = encode_sts(0x7A, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // Spin at this PC.
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF); // RJMP -1

        // ISR handler word address = ADC_VECT * 2. Place a SEI+RETI sequence so
        // the test can observe the handler being entered. Use a sentinel marker:
        // the ISR writes a value into SRAM so we can confirm it ran.
        // Handler: LDI R20, 0xAB ; STS 0x0200, R20 ; RETI
        let vec_word = (crate::adc::ADC_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        // LDI R20, 0xAB
        sys.load_flash(vec_byte, &encode_ldi(20, 0xAB).to_le_bytes());
        // STS 0x0200, R20
        let (w1, w2) = encode_sts(0x0200, 20);
        sys.load_flash(vec_byte + 2, &w1.to_le_bytes());
        sys.load_flash(vec_byte + 4, &w2.to_le_bytes());
        // RETI (0x9518)
        sys.load_flash(vec_byte + 6, &0x9518u16.to_le_bytes());

        // Run until the ISR has written its sentinel or the budget is exhausted.
        let mut entered_vector = false;
        for _ in 0..(25 * 128 + 400) {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered_vector = true;
            }
        }

        assert!(
            entered_vector,
            "execution should have entered the ADC vector at word {}",
            vec_word
        );
        // The ISR sentinel must have been written to SRAM 0x0200.
        assert_eq!(
            sys.bus.peek_u8(0x0200),
            Some(0xAB),
            "ADC ISR should have executed and written its sentinel"
        );
        // After RETI, execution returns to the spin loop.
        assert_eq!(sys.cpu.pc, spin_pc, "RETI returns to the spin loop");
    }

    #[test]
    fn spi_master_transfer_via_bus() {
        // Firmware: enable SPI master at /4, write SPDR to start a transfer,
        // poll until SPIF is set, then read SPDR. The injected MISO byte must
        // appear in the receive buffer.
        let mut sys = Atmega328pSystem::new();
        // MISO is not connected and reads high. SS is a pulled-up input.
        let pins = 1 << 2 | 1 << 4;
        sys.gpio.portb.set_host_input(pins, pins);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };

        // LDI R16, SPE|MSTR = 0x40|0x10 = 0x50 ; STS SPCR(0x4C), R16
        emit(&mut sys, &mut pc, encode_ldi(16, 0x50));
        let (w1, w2) = encode_sts(0x4C, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, 0xC3 ; STS SPDR(0x4E), R16  (start transfer)
        emit(&mut sys, &mut pc, encode_ldi(16, 0xC3));
        let (w1, w2) = encode_sts(0x4E, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // RJMP -1 (spin while the transfer runs)
        emit(&mut sys, &mut pc, 0xCFFF);

        for _ in 0..4 {
            sys.step_one();
        }
        for _ in 0..(8 * 4 + 20) {
            sys.step_one();
        }

        assert!(
            sys.spi.io_read_raw(0x4D).unwrap() & (1 << 7) != 0,
            "SPIF should be set after transfer completes"
        );
        assert_eq!(
            sys.spi.io_read_raw(0x4E),
            Some(0xFF),
            "received MISO byte readable via SPDR"
        );
    }

    /// Drive a single TWI step from firmware: write a TWCR value and run enough
    /// steps for the action (default 9 cycles) to complete. Returns once TWINT
    /// is observed set again (or the budget is exhausted).
    fn twi_run_steps(sys: &mut Atmega328pSystem, steps: usize) {
        for _ in 0..steps {
            sys.step_one();
        }
    }

    #[test]
    fn twi_master_write_via_bus() {
        // Firmware performs START → SLA+W(0x50) → data 0x77 against an injected
        // MemSlave, polling TWINT between phases. We verify the slave received
        // the byte and the status codes progressed correctly.
        use crate::twi::{MemSlave, TW_MT_DATA_ACK, TW_MT_SLA_ACK, TW_START};

        let mut sys = Atmega328pSystem::new();
        sys.twi.set_action_cycles(4);
        sys.set_twi_bus(Box::new(MemSlave::new(0x50, vec![0; 8])));

        // We drive the TWI register sequence directly via firmware STS writes,
        // interleaving spin steps for the bus actions to complete.
        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };

        // R16 = TWINT|TWSTA|TWEN = 0x80|0x20|0x04 = 0xA4 ; STS TWCR, R16 (START)
        emit(&mut sys, &mut pc, encode_ldi(16, 0xA4));
        let (w1, w2) = encode_sts(0xBC, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // Spin (RJMP -1) — placeholder, we step manually.
        let spin = pc;
        emit(&mut sys, &mut pc, 0xCFFF);

        // Execute LDI + STS TWCR (START), then spin for the action to complete.
        sys.step_one(); // LDI
        sys.step_one(); // STS TWCR
        twi_run_steps(&mut sys, 10);
        assert_eq!(sys.twi.status(), TW_START, "START transmitted");
        assert!(sys.twi.twint(), "TWINT set after START");

        // Now load SLA+W into TWDR, then write TWCR to clear TWINT (transmit).
        sys.cpu.pc = (spin / 2) as u32; // not used; we overwrite flash below
        // Rebuild program at PC 0: LDI R16, SLA+W ; STS TWDR ; LDI R16, go ; STS TWCR
        let mut p2 = 0usize;
        emit(&mut sys, &mut p2, encode_ldi(16, 0x50 << 1)); // SLA+W
        let (w1, w2) = encode_sts(0xBB, 16); // STS TWDR
        emit(&mut sys, &mut p2, w1);
        emit(&mut sys, &mut p2, w2);
        emit(&mut sys, &mut p2, encode_ldi(16, 0x84)); // TWINT|TWEN = 0x80|0x04
        let (w1, w2) = encode_sts(0xBC, 16); // STS TWCR
        emit(&mut sys, &mut p2, w1);
        emit(&mut sys, &mut p2, w2);
        emit(&mut sys, &mut p2, 0xCFFF);
        sys.cpu.pc = 0;
        for _ in 0..4 {
            sys.step_one();
        }
        twi_run_steps(&mut sys, 10);
        assert_eq!(sys.twi.status(), TW_MT_SLA_ACK, "SLA+W ACK");

        // Transmit data byte 0x77.
        let mut p3 = 0usize;
        emit(&mut sys, &mut p3, encode_ldi(16, 0x77));
        let (w1, w2) = encode_sts(0xBB, 16); // STS TWDR
        emit(&mut sys, &mut p3, w1);
        emit(&mut sys, &mut p3, w2);
        emit(&mut sys, &mut p3, encode_ldi(16, 0x84)); // TWINT|TWEN
        let (w1, w2) = encode_sts(0xBC, 16); // STS TWCR
        emit(&mut sys, &mut p3, w1);
        emit(&mut sys, &mut p3, w2);
        emit(&mut sys, &mut p3, 0xCFFF);
        sys.cpu.pc = 0;
        for _ in 0..4 {
            sys.step_one();
        }
        twi_run_steps(&mut sys, 10);
        assert_eq!(sys.twi.status(), TW_MT_DATA_ACK, "data ACK");
        assert_eq!(
            sys.twi.io_read(0xB9).unwrap() & 0xF8,
            TW_MT_DATA_ACK,
            "TWSR via bus reflects data ACK"
        );
    }

    #[test]
    fn spi_spif_clears_via_spsr_read_then_spdr_read() {
        // After a transfer, SPIF is cleared by reading SPSR then reading SPDR
        // across two instructions, mirroring hardware.
        let mut sys = Atmega328pSystem::new();
        sys.gpio.portb.set_host_input(1 << 2, 1 << 2);
        sys.spi.io_write(0x4C, 0x50); // SPE|MSTR, /4
        sys.spi.io_write(0x4E, 0x00); // start transfer directly
        sys.spi.answer(0x11);
        for _ in 0..(8 * 4 + 4) {
            sys.spi.tick();
        }
        assert!(
            sys.spi.io_read_raw(0x4D).unwrap() & (1 << 7) != 0,
            "SPIF set"
        );

        let mut pc = 0usize;
        // LDS R18, SPSR(0x4D)
        let (w1, w2) = encode_lds(18, 0x4D);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());
        pc += 4;
        // LDS R19, SPDR(0x4E)
        let (w1, w2) = encode_lds(19, 0x4E);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());

        sys.step_one(); // LDS SPSR (arms clear)
        assert_eq!(sys.cpu.r[18] & (1 << 7), 1 << 7, "SPSR read sees SPIF");
        sys.step_one(); // LDS SPDR (completes clear, returns RX byte)
        assert_eq!(sys.cpu.r[19], 0x11, "SPDR read returns received byte");
        assert_eq!(
            sys.spi.io_read_raw(0x4D).unwrap() & (1 << 7),
            0,
            "SPIF cleared after SPSR-read then SPDR-read"
        );
    }

    #[test]
    fn spi_spif_preserved_when_transfer_completes_during_spsr_read_instruction() {
        // Regression: the SPIF/WCOL clear latch must be armed from the SPSR value
        // the CPU actually read for the SPSR-read instruction, not the live SPSR.
        //
        // Scenario: a /4 transfer (32 cycles) is pre-advanced so it has exactly
        // 2 cycles left — i.e. it completes during the 2 ticks of the LDS that
        // reads SPSR. At execute time the CPU reads SPSR with SPIF *clear*. If the
        // clear latch were armed from the live (post-tick) SPSR — which now has
        // SPIF set — the following SPDR access would clear that freshly-set SPIF,
        // and a polling/fixed-delay firmware would miss the completion flag.
        //
        // With the snapshot-based arming, SPIF read as clear → no clear armed →
        // the newly-set SPIF survives the subsequent SPDR access.
        let mut sys = Atmega328pSystem::new();
        sys.gpio.portb.set_host_input(1 << 2, 1 << 2);
        sys.spi.io_write(0x4C, 0x50); // SPE|MSTR, /4 (32-cycle transfer)
        sys.spi.io_write(0x4E, 0x00); // start transfer directly
        sys.spi.answer(0x11);

        // Advance until exactly 2 system clocks remain (LDS SPSR ticks twice).
        for _ in 0..(8 * 4 - 2) {
            assert!(!sys.spi.tick(), "transfer must not complete during priming");
        }
        assert!(
            sys.spi.io_read_raw(0x4D).unwrap() & (1 << 7) == 0,
            "SPIF still clear just before the SPSR-read instruction runs"
        );

        let mut pc = 0usize;
        // LDS R18, SPSR(0x4D) — CPU reads SPIF=clear; transfer completes mid-tick.
        let (w1, w2) = encode_lds(18, 0x4D);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());
        pc += 4;
        // LDS R19, SPDR(0x4E) — must NOT clear the freshly-set SPIF.
        let (w1, w2) = encode_lds(19, 0x4E);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());

        sys.step_one(); // LDS SPSR: reads SPIF=clear, transfer completes in ticks
        assert_eq!(
            sys.cpu.r[18] & (1 << 7),
            0,
            "CPU read SPSR with SPIF clear (pre-execution value)"
        );
        assert!(
            sys.spi.io_read_raw(0x4D).unwrap() & (1 << 7) != 0,
            "transfer completed during the instruction → live SPIF is set"
        );

        sys.step_one(); // LDS SPDR: snapshot-armed latch was empty → no clear
        assert!(
            sys.spi.io_read_raw(0x4D).unwrap() & (1 << 7) != 0,
            "freshly-set SPIF preserved: SPDR access did not clear it because the \
             clear latch was armed from the SPIF=clear value the CPU read"
        );
        assert_eq!(
            sys.cpu.r[19], 0x11,
            "SPDR read still returns the received byte"
        );
    }

    #[test]
    fn spi_interrupt_fires() {
        // Configure SPIE, start a transfer, and verify the SPI_STC_vect handler
        // (vector 17, word addr 0x22) is entered when the transfer completes.
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.gpio.portb.set_host_input(1 << 2, 1 << 2);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, 0x9478); // SEI
        // LDI R16, SPIE|SPE|MSTR = 0x80|0x40|0x10 = 0xD0 ; STS SPCR, R16
        emit(&mut sys, &mut pc, encode_ldi(16, 0xD0));
        let (w1, w2) = encode_sts(0x4C, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, 0x99 ; STS SPDR, R16 (start transfer)
        emit(&mut sys, &mut pc, encode_ldi(16, 0x99));
        let (w1, w2) = encode_sts(0x4E, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF); // RJMP -1

        // ISR at vector word addr: LDI R20, 0xAB ; STS 0x0200, R20 ; RETI
        let vec_word = (crate::spi::SPI_STC_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        sys.load_flash(vec_byte, &encode_ldi(20, 0xAB).to_le_bytes());
        let (w1, w2) = encode_sts(0x0200, 20);
        sys.load_flash(vec_byte + 2, &w1.to_le_bytes());
        sys.load_flash(vec_byte + 4, &w2.to_le_bytes());
        sys.load_flash(vec_byte + 6, &0x9518u16.to_le_bytes()); // RETI

        let mut entered_vector = false;
        for _ in 0..(8 * 4 + 100) {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered_vector = true;
            }
        }

        assert!(
            entered_vector,
            "execution should have entered the SPI_STC vector at word {}",
            vec_word
        );
        assert_eq!(
            sys.bus.peek_u8(0x0200),
            Some(0xAB),
            "SPI ISR should have executed and written its sentinel"
        );
        assert_eq!(sys.cpu.pc, spin_pc, "RETI returns to the spin loop");
    }

    #[test]
    fn twi_interrupt_fires_on_start_complete() {
        // Configure TWIE and SEI, issue a START, and verify the TWI_vect ISR
        // (vector 24, word 0x30) runs when the START completes.
        use crate::twi::TWI_VECT;

        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.twi.set_action_cycles(4);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, 0x9478); // SEI
        // R16 = TWINT|TWSTA|TWEN|TWIE = 0x80|0x20|0x04|0x01 = 0xA5
        emit(&mut sys, &mut pc, encode_ldi(16, 0xA5));
        let (w1, w2) = encode_sts(0xBC, 16); // STS TWCR
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF); // RJMP -1

        // ISR at vector 24: LDI R20, 0xBE ; STS 0x0210, R20 ; clear TWINT ; RETI.
        let vec_word = (TWI_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        let mut vpc = vec_byte;
        let vemit = |sys: &mut Atmega328pSystem, vpc: &mut usize, w: u16| {
            sys.load_flash(*vpc, &w.to_le_bytes());
            *vpc += 2;
        };
        vemit(&mut sys, &mut vpc, encode_ldi(20, 0xBE));
        let (w1, w2) = encode_sts(0x0210, 20);
        vemit(&mut sys, &mut vpc, w1);
        vemit(&mut sys, &mut vpc, w2);
        // End the transaction with a STOP, which clears TWINT and releases the
        // bus: R21 = TWINT|TWSTO|TWEN = 0x80|0x10|0x04 = 0x94 ; STS TWCR, R21.
        vemit(&mut sys, &mut vpc, encode_ldi(21, 0x94));
        let (w1, w2) = encode_sts(0xBC, 21);
        vemit(&mut sys, &mut vpc, w1);
        vemit(&mut sys, &mut vpc, w2);
        vemit(&mut sys, &mut vpc, 0x9518); // RETI

        let mut entered = false;
        for _ in 0..200 {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered = true;
            }
        }
        assert!(entered, "execution entered TWI vector at word {}", vec_word);
        assert_eq!(
            sys.bus.peek_u8(0x0210),
            Some(0xBE),
            "TWI ISR ran and wrote its sentinel"
        );
        assert_eq!(sys.cpu.pc, spin_pc, "RETI returns to the spin loop");
        // TWINT was cleared by the ISR, so no IRQ remains pending.
        assert!(!sys.twi.twint(), "TWINT cleared by ISR");
    }

    #[test]
    fn eeprom_write_via_bus() {
        // Canonical avr-libc-style write sequence executed by firmware:
        // load EEAR/EEDR via STS, arm EEMPE, then start with EEPE — all
        // through the bus path so we exercise the full sync pipeline.
        let mut sys = Atmega328pSystem::new();
        sys.eeprom.set_write_cycles(20);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };

        // LDI R16, 0x05 ; STS EEARL(0x41), R16
        emit(&mut sys, &mut pc, encode_ldi(16, 0x05));
        let (w1, w2) = encode_sts(0x41, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, 0x00 ; STS EEARH(0x42), R16
        emit(&mut sys, &mut pc, encode_ldi(16, 0x00));
        let (w1, w2) = encode_sts(0x42, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, 0xC3 ; STS EEDR(0x40), R16
        emit(&mut sys, &mut pc, encode_ldi(16, 0xC3));
        let (w1, w2) = encode_sts(0x40, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, EEMPE ; STS EECR(0x3F), R16 (arm)
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 2));
        let (w1, w2) = encode_sts(0x3F, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, EEPE ; STS EECR(0x3F), R16 (start)
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 1));
        let (w1, w2) = encode_sts(0x3F, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // RJMP -1 (spin while EEPE is high)
        emit(&mut sys, &mut pc, 0xCFFF);

        // Execute the setup (10 instructions), then spin enough for the
        // 20-cycle write to complete.
        for _ in 0..10 {
            sys.step_one();
        }
        for _ in 0..30 {
            sys.step_one();
        }

        assert_eq!(sys.eeprom.cell(0x005), 0xC3, "cell programmed via firmware");
        assert!(!sys.eeprom.is_busy(), "EEPE cleared after completion");
        assert_eq!(
            sys.read_memory_u64(0x3F, mimop::assert_dsl::MemWidth::U8)
                .unwrap()
                & (1 << 1),
            0,
            "EECR.EEPE reads back as 0 once write completes"
        );
    }

    #[test]
    fn eeprom_read_via_bus_charges_cpu_stall() {
        // Reading the EEPROM costs 4 extra system clocks on top of the STS
        // that wrote EERE=1 (the AVR halts the CPU while the cell is sensed).
        let mut sys = Atmega328pSystem::new();
        sys.eeprom.set_cell(0x012, 0x9E);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        // LDI R16, 0x12 ; STS EEARL, R16
        emit(&mut sys, &mut pc, encode_ldi(16, 0x12));
        let (w1, w2) = encode_sts(0x41, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, 0x00 ; STS EEARH, R16
        emit(&mut sys, &mut pc, encode_ldi(16, 0x00));
        let (w1, w2) = encode_sts(0x42, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, EERE ; STS EECR, R16
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 0));
        let (w1, w2) = encode_sts(0x3F, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // Setup: LDI + STS EEARL + LDI + STS EEARH = 4 instructions.
        for _ in 0..4 {
            sys.step_one();
        }
        let tick_before_eere = sys.current_tick.0;

        sys.step_one(); // LDI R16, EERE (1 cycle)
        sys.step_one(); // STS EECR — 2 cycles + 4-cycle EERE stall
        let delta = sys.current_tick.0 - tick_before_eere;
        assert_eq!(
            delta,
            1 + 2 + 4,
            "LDI(1) + STS(2) + EERE stall(4) = 7 cycles"
        );

        // LDS R17, EEDR(0x40)
        let (w1, w2) = encode_lds(17, 0x40);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        sys.step_one(); // LDS EEDR
        assert_eq!(sys.cpu.r[17], 0x9E, "EEDR holds the read cell value");
    }

    #[test]
    fn eeprom_interrupt_fires_on_write_complete() {
        // Wire EERIE into the canonical write sequence; the EE_READY ISR
        // (vector 22, word 0x2C) must run when EEPE drops.
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.eeprom.set_write_cycles(20);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, 0x9478); // SEI
        // LDI R16, 0x00 ; STS EEARL/EEARH ; LDI R16, 0xAB ; STS EEDR.
        emit(&mut sys, &mut pc, encode_ldi(16, 0x00));
        let (w1, w2) = encode_sts(0x41, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        let (w1, w2) = encode_sts(0x42, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, encode_ldi(16, 0xAB));
        let (w1, w2) = encode_sts(0x40, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // EEMPE arm.
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 2));
        let (w1, w2) = encode_sts(0x3F, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // EEPE | EERIE start.
        emit(&mut sys, &mut pc, encode_ldi(16, (1 << 1) | (1 << 3)));
        let (w1, w2) = encode_sts(0x3F, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF); // RJMP -1

        // ISR: write sentinel into SRAM and clear EERIE so the level-IRQ
        // deasserts (otherwise it would fire forever once idle).
        let vec_word = (crate::eeprom::EE_READY_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        let mut vpc = vec_byte;
        let vemit = |sys: &mut Atmega328pSystem, vpc: &mut usize, w: u16| {
            sys.load_flash(*vpc, &w.to_le_bytes());
            *vpc += 2;
        };
        vemit(&mut sys, &mut vpc, encode_ldi(20, 0xBE));
        let (w1, w2) = encode_sts(0x0220, 20);
        vemit(&mut sys, &mut vpc, w1);
        vemit(&mut sys, &mut vpc, w2);
        // Clear EERIE: LDI R21, 0 ; STS EECR, R21.
        vemit(&mut sys, &mut vpc, encode_ldi(21, 0));
        let (w1, w2) = encode_sts(0x3F, 21);
        vemit(&mut sys, &mut vpc, w1);
        vemit(&mut sys, &mut vpc, w2);
        vemit(&mut sys, &mut vpc, 0x9518); // RETI

        let mut entered = false;
        for _ in 0..200 {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered = true;
            }
        }

        assert!(
            entered,
            "execution entered the EE_READY vector at word {}",
            vec_word
        );
        assert_eq!(
            sys.bus.peek_u8(0x0220),
            Some(0xBE),
            "EE_READY ISR ran and wrote its sentinel"
        );
        assert_eq!(sys.eeprom.cell(0), 0xAB, "cell was programmed");
        assert_eq!(sys.cpu.pc, spin_pc, "RETI returns to the spin loop");
        assert!(
            !sys.eeprom.pending_irq(),
            "ISR cleared EERIE → no further IRQs pending"
        );
    }

    #[test]
    fn ac_aco_reads_back_via_acsr() {
        // Inject AIN0 > AIN1 and read ACSR via LDS; ACO (bit 5) must be 1.
        let mut sys = Atmega328pSystem::new();
        sys.ac.set_ain0_mv(3000);
        sys.ac.set_ain1_mv(500);

        // NOP (synchronization of ACO) ; LDS R20, ACSR(0x50)
        let (w1, w2) = encode_lds(20, 0x50);
        sys.load_flash(0, &[0; 2]);
        sys.load_flash(2, &w1.to_le_bytes());
        sys.load_flash(4, &w2.to_le_bytes());
        sys.step_one();
        sys.step_one();
        assert!(
            sys.cpu.r[20] & (1 << 5) != 0,
            "ACO via bus reads as 1 (AIN0 > AIN1)"
        );
    }

    #[test]
    fn ac_disabled_via_acd_forces_aco_zero() {
        let mut sys = Atmega328pSystem::new();
        sys.ac.set_ain0_mv(3000);
        sys.ac.set_ain1_mv(500);

        // LDI R16, 1<<7 (ACD) ; STS ACSR, R16
        sys.load_flash(0, &encode_ldi(16, 1 << 7).to_le_bytes());
        let (w1, w2) = encode_sts(0x50, 16);
        sys.load_flash(2, &w1.to_le_bytes());
        sys.load_flash(4, &w2.to_le_bytes());
        // NOP (synchronization of ACO) ; LDS R20, ACSR
        let (w1, w2) = encode_lds(20, 0x50);
        sys.load_flash(6, &[0; 2]);
        sys.load_flash(8, &w1.to_le_bytes());
        sys.load_flash(10, &w2.to_le_bytes());

        for _ in 0..4 {
            sys.step_one();
        }
        assert!(
            sys.cpu.r[20] & (1 << 5) == 0,
            "ACD=1 forces ACO=0 even when AIN0 > AIN1"
        );
    }

    #[test]
    fn ac_interrupt_fires_on_rising_edge() {
        // Configure ACIS=11 (rising), ACIE, enable globally, then flip the AC
        // output by injecting a higher AIN0. The ANALOG_COMP vector (23) must run.
        use crate::analog_comparator::ANALOG_COMP_VECT;

        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        // Start with AIN0 < AIN1 so ACO=0.
        sys.ac.set_ain0_mv(100);
        sys.ac.set_ain1_mv(2000);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, 0x9478); // SEI
        // LDI R16, ACIE|ACIS=11 = (1<<3) | 0b11 = 0x0B ; STS ACSR, R16.
        emit(&mut sys, &mut pc, encode_ldi(16, (1 << 3) | 0b11));
        let (w1, w2) = encode_sts(0x50, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // Spin while ACO stays low (no edge yet).
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF);

        // ISR: LDI R20, 0xAC ; STS 0x0230, R20 ; RETI.
        let vec_word = (ANALOG_COMP_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        sys.load_flash(vec_byte, &encode_ldi(20, 0xAC).to_le_bytes());
        let (w1, w2) = encode_sts(0x0230, 20);
        sys.load_flash(vec_byte + 2, &w1.to_le_bytes());
        sys.load_flash(vec_byte + 4, &w2.to_le_bytes());
        sys.load_flash(vec_byte + 6, &0x9518u16.to_le_bytes()); // RETI

        // Run setup + a few spins; no IRQ yet because ACO is steady-low.
        for _ in 0..10 {
            sys.step_one();
        }
        assert!(
            !sys.ac.pending_irq(),
            "no IRQ before the rising edge is created"
        );
        assert_ne!(
            sys.cpu.pc as usize, vec_word,
            "ISR has not been entered yet"
        );

        // Inject the rising edge: AIN0 > AIN1.
        sys.ac.set_ain0_mv(3000);

        let mut entered_vector = false;
        for _ in 0..200 {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered_vector = true;
            }
        }

        assert!(
            entered_vector,
            "execution should have entered the ANALOG_COMP vector at word {}",
            vec_word
        );
        assert_eq!(
            sys.bus.peek_u8(0x0230),
            Some(0xAC),
            "AC ISR should have executed and written its sentinel"
        );
        assert_eq!(sys.cpu.pc, spin_pc, "RETI returns to the spin loop");
        // ACI was auto-cleared on entry and the ISR didn't re-edge ACO, so no
        // further IRQ is pending.
        assert!(!sys.ac.pending_irq(), "ACI cleared on entry");
    }

    #[test]
    fn ac_acme_routes_adc_mux_to_negative_input() {
        // ACME=1 with ADEN=0 routes the ADC mux voltage as the AC's negative
        // input. With AIN0=2000mV positive and ADMUX=ADC0 holding 3000mV, ACO=0;
        // re-injecting 500mV on ADC0 makes ACO=1. We exercise this via the bus
        // by writing ADCSRB.ACME and reading ACSR. The negative-input voltage
        // is now sourced from the ADC peripheral's per-channel injection so the
        // wiring matches real hardware behaviour.
        let mut sys = Atmega328pSystem::new();
        sys.ac.set_ain0_mv(2000);
        sys.ac.set_ain1_mv(0); // ignored when ACME routes to mux
        sys.adc.inject_channel_mv(0, 3000); // ADMUX defaults to 0 → ADC0

        // LDI R16, 1<<6 (ACME) ; STS ADCSRB(0x7B), R16.
        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 6));
        let (w1, w2) = encode_sts(0x7B, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // NOP (synchronization of ACO) ; LDS R20, ACSR
        emit(&mut sys, &mut pc, 0);
        let (w1, w2) = encode_lds(20, 0x50);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);

        for _ in 0..4 {
            sys.step_one();
        }
        assert!(
            sys.cpu.r[20] & (1 << 5) == 0,
            "ACME routes ADC0 (3000mV) to negative → ACO=0 (AIN0 2000mV < mux)"
        );

        // Now lower the mux below AIN0 and re-read.
        sys.adc.inject_channel_mv(0, 500);
        let (w1, w2) = encode_lds(21, 0x50);
        emit(&mut sys, &mut pc, 0); // NOP
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        sys.step_one();
        sys.step_one();
        assert!(
            sys.cpu.r[21] & (1 << 5) != 0,
            "AIN0 (2000mV) > mux (500mV) → ACO=1"
        );
    }

    #[test]
    fn ac_acme_tracks_admux_channel_switch() {
        // Regression: when ACME=1 && ADEN=0, the AC's negative input must reflect
        // the current ADMUX MUX[3:0] selection from the ADC peripheral, not a
        // stale AC-local snapshot. Two ADC channels are injected with distinct
        // voltages; switching ADMUX between them must flip ACO accordingly.
        let mut sys = Atmega328pSystem::new();
        sys.ac.set_ain0_mv(1500);
        sys.ac.set_ain1_mv(0); // ignored: ACME routes to mux

        // ADC2 → 2500mV (above AIN0 → ACO=0), ADC3 → 500mV (below AIN0 → ACO=1).
        sys.adc.inject_channel_mv(2, 2500);
        sys.adc.inject_channel_mv(3, 500);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        // LDI R16, 1<<6 ; STS ADCSRB(0x7B), R16   ; set ACME, leave ADEN=0
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 6));
        let (w1, w2) = encode_sts(0x7B, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R17, 2 ; STS ADMUX(0x7C), R17       ; MUX = 0b0010 → ADC2
        emit(&mut sys, &mut pc, encode_ldi(17, 0b0010));
        let (w1, w2) = encode_sts(0x7C, 17);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, 0); // NOP (synchronization of ACO)
        // LDS R20, ACSR
        let (w1, w2) = encode_lds(20, 0x50);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R18, 3 ; STS ADMUX, R18             ; switch to ADC3
        emit(&mut sys, &mut pc, encode_ldi(18, 0b0011));
        let (w1, w2) = encode_sts(0x7C, 18);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, 0);
        // LDS R21, ACSR
        let (w1, w2) = encode_lds(21, 0x50);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);

        for _ in 0..10 {
            sys.step_one();
        }
        assert!(
            sys.cpu.r[20] & (1 << 5) == 0,
            "ADMUX=ADC2 (2500mV) > AIN0 (1500mV) → ACO=0 (R20=0x{:02X})",
            sys.cpu.r[20]
        );
        assert!(
            sys.cpu.r[21] & (1 << 5) != 0,
            "ADMUX=ADC3 (500mV) < AIN0 (1500mV) → ACO=1 (must track ADMUX switch) (R21=0x{:02X})",
            sys.cpu.r[21]
        );
    }

    /// Set the PD2 pin input level via the GPIO input register before any
    /// step has run. Used by ext-int tests to drive INT0 transitions.
    fn drive_pd_bit(sys: &mut Atmega328pSystem, bit: u8, high: bool) {
        let mask = 1u8 << bit;
        if high {
            sys.gpio
                .portd
                .set_pin_input(sys.gpio.portd.pin_input() | mask);
        } else {
            sys.gpio
                .portd
                .set_pin_input(sys.gpio.portd.pin_input() & !mask);
        }
    }

    /// Place the main program at a byte offset that lies past the vector
    /// table so vector-1..5 ISRs don't collide with setup code. PC=0 holds
    /// `RJMP +offset` to jump over the vectors at reset.
    const MAIN_PC_WORD: u32 = 0x40;
    const MAIN_PC_BYTE: usize = (MAIN_PC_WORD * 2) as usize;

    /// Install a `RJMP MAIN_PC_WORD-1` at flash byte 0 so reset jumps to main.
    fn install_reset_jump(sys: &mut Atmega328pSystem) {
        // RJMP k: 1100_kkkk_kkkk_kkkk (signed 12-bit). Target = PC+1+k where
        // PC is the next-PC after the RJMP word. We're at PC=0, so next-PC=1
        // and k = MAIN_PC_WORD - 1.
        let k = (MAIN_PC_WORD - 1) as u16 & 0x0FFF;
        let rjmp = 0xC000 | k;
        sys.load_flash(0, &rjmp.to_le_bytes());
    }

    #[test]
    fn int0_any_edge_fires_isr() {
        // Configure INT0 any-edge, enable global IRQ, and verify that toggling
        // PD2 from low to high enters the INT0 vector (word addr 0x02).
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.gpio.portd.set_pin_input(0b1111_1011); // PD2 low initially
        install_reset_jump(&mut sys);

        let mut pc = MAIN_PC_BYTE;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, encode_ldi(16, 0x01)); // ISC0=01 any edge
        let (w1, w2) = encode_sts(0x69, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // Clear any stale INTFx latched by the default low-level reset state.
        let (w1, w2) = encode_sts(0x3C, 16); // STS EIFR, R16 (=0x01 → clears INTF0)
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        let (w1, w2) = encode_sts(0x3D, 16); // STS EIMSK, R16 (=0x01)
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, 0x9478); // SEI — enable IRQs after EIFR cleared
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF); // RJMP -1

        // ISR at INT0_VECT (word 0x02): LDI R20, 0xE0 ; STS 0x0250, R20 ; RETI.
        let vec_word = (crate::extint::INT0_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        sys.load_flash(vec_byte, &encode_ldi(20, 0xE0).to_le_bytes());
        let (w1, w2) = encode_sts(0x0250, 20);
        sys.load_flash(vec_byte + 2, &w1.to_le_bytes());
        sys.load_flash(vec_byte + 4, &w2.to_le_bytes());
        sys.load_flash(vec_byte + 6, &0x9518u16.to_le_bytes()); // RETI

        // Run RJMP-to-main + 5 setup instructions, then stimulate the edge.
        for _ in 0..(1 + 5) {
            sys.step_one();
        }
        // Sanity: any stale INTF0 from default-low-level mode must be cleared
        // by the STS EIFR above; the ISR sentinel must still be untouched.
        assert!(
            !sys.extint.int0_pending(),
            "spurious INT0 must be cleared before driving the edge"
        );
        assert_eq!(sys.bus.peek_u8(0x0250), Some(0x00));

        drive_pd_bit(&mut sys, 2, true);

        let mut entered = false;
        for _ in 0..40 {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered = true;
            }
        }
        assert!(entered, "INT0 ISR should have run");
        assert_eq!(
            sys.bus.peek_u8(0x0250),
            Some(0xE0),
            "INT0 ISR wrote its sentinel"
        );
        assert_eq!(sys.cpu.pc, spin_pc, "RETI returns to the spin loop");
        assert!(!sys.extint.int0_pending());
    }

    #[test]
    fn int0_falling_mode_ignores_rising() {
        // ISC0=10 falling. Start with PD2 high (so the default-low-level
        // EICRA=00 reset state doesn't latch INTF0 before firmware reprograms
        // the trigger mode). Drive a rising edge and confirm no ISR runs;
        // then drive a falling edge and verify the ISR runs.
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.gpio.portd.set_pin_input(0xFF); // PD2 high
        install_reset_jump(&mut sys);

        let mut pc = MAIN_PC_BYTE;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, encode_ldi(16, 0b10)); // ISC0=falling
        let (w1, w2) = encode_sts(0x69, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // Clear any stale INTFx (defensive — PD2 high at reset means none
        // should be latched, but mirror real firmware practice).
        emit(&mut sys, &mut pc, encode_ldi(16, 0x03));
        let (w1, w2) = encode_sts(0x3C, 16); // STS EIFR
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, encode_ldi(16, 0x01));
        let (w1, w2) = encode_sts(0x3D, 16); // STS EIMSK
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, 0x9478); // SEI
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF);

        let vec_word = (crate::extint::INT0_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        sys.load_flash(vec_byte, &encode_ldi(20, 0xE0).to_le_bytes());
        let (w1, w2) = encode_sts(0x0251, 20);
        sys.load_flash(vec_byte + 2, &w1.to_le_bytes());
        sys.load_flash(vec_byte + 4, &w2.to_le_bytes());
        sys.load_flash(vec_byte + 6, &0x9518u16.to_le_bytes());

        // Setup is 7 instructions: LDI EICRA, STS, LDI EIFR, STS, LDI EIMSK,
        // STS, SEI. Plus the 1 reset RJMP.
        for _ in 0..(1 + 7) {
            sys.step_one();
        }
        assert!(
            !sys.extint.int0_pending(),
            "no pending INT0 before stimulus"
        );

        // PD2 is high; in falling-mode no IRQ pends. First confirm a rising
        // edge alone is ignored. Because PD2 is already high we cannot drive
        // "high" directly — instead we cleanly reset the previous-pin
        // snapshot so the next observe sees the same level and detects no
        // edge, then drive a falling edge afterwards.
        //
        // Concretely: prime_pins resets the snapshot to PD2=high; we then
        // observe-via-step with PD2=high (no edge). Any rising-edge "stimulus"
        // is a no-op against the current high level, so the absence of an ISR
        // call demonstrates that level-only inputs do not spuriously fire.
        sys.extint.prime_pins(
            sys.gpio.portb.read_pin(),
            sys.gpio.portc.read_pin(),
            sys.gpio.portd.read_pin(),
        );
        for _ in 0..10 {
            sys.step_one();
        }
        assert_eq!(
            sys.bus.peek_u8(0x0251),
            Some(0x00),
            "no transition → no ISR in falling-mode"
        );
        assert_eq!(sys.cpu.pc, spin_pc);

        // A fresh falling edge must invoke the ISR.
        drive_pd_bit(&mut sys, 2, false);
        let mut entered = false;
        for _ in 0..40 {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered = true;
            }
        }
        assert!(entered, "falling edge fires INT0");
        assert_eq!(sys.bus.peek_u8(0x0251), Some(0xE0));

        // A rising edge must leave INTF0 clear. Retarget the
        // ISR sentinel to a fresh SRAM cell (0x0253) so we can tell whether
        // the ISR runs without the residual 0xE0 from the falling edge
        // poisoning the assertion.
        let (w1, w2) = encode_sts(0x0253, 20);
        sys.load_flash(vec_byte + 2, &w1.to_le_bytes());
        sys.load_flash(vec_byte + 4, &w2.to_le_bytes());

        drive_pd_bit(&mut sys, 2, true);
        for _ in 0..10 {
            sys.step_one();
        }
        assert!(
            !sys.extint.int0_pending(),
            "rising edge must not assert INT0 in falling-mode"
        );
        assert_eq!(
            sys.bus.peek_u8(0x0253),
            Some(0x00),
            "rising edge: ISR must not run"
        );
    }

    #[test]
    fn pcint0_isr_fires_on_masked_pin_change() {
        // PCMSK0 enables PB3 only. Toggling PB3 must enter PCINT0_vect.
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.gpio.portb.set_pin_input(0xFF);
        install_reset_jump(&mut sys);

        let mut pc = MAIN_PC_BYTE;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        // STS PCMSK0(0x6B) = 1<<3
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 3));
        let (w1, w2) = encode_sts(0x6B, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // STS PCICR(0x68) = 1 (PCIE0)
        emit(&mut sys, &mut pc, encode_ldi(16, 1));
        let (w1, w2) = encode_sts(0x68, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, 0x9478); // SEI (after mask/enable configured)
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF);

        let vec_word = (crate::extint::PCINT0_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        sys.load_flash(vec_byte, &encode_ldi(20, 0xCA).to_le_bytes());
        let (w1, w2) = encode_sts(0x0260, 20);
        sys.load_flash(vec_byte + 2, &w1.to_le_bytes());
        sys.load_flash(vec_byte + 4, &w2.to_le_bytes());
        sys.load_flash(vec_byte + 6, &0x9518u16.to_le_bytes());

        // Reset RJMP + 5 setup instructions (LDI/STS PCMSK0, LDI/STS PCICR, SEI).
        for _ in 0..(1 + 5) {
            sys.step_one();
        }
        sys.gpio
            .portb
            .set_pin_input(sys.gpio.portb.pin_input() ^ 1 << 3);
        let mut entered = false;
        for _ in 0..40 {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered = true;
            }
        }
        assert!(entered, "PCINT0 ISR should have run on PB3 change");
        assert_eq!(sys.bus.peek_u8(0x0260), Some(0xCA));
        assert_eq!(sys.cpu.pc, spin_pc);
    }

    #[test]
    fn pcint0_unmasked_pin_change_is_ignored() {
        // PCMSK0 enables PB3 only; change PB4 — no ISR.
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.gpio.portb.set_pin_input(0xFF);
        install_reset_jump(&mut sys);

        let mut pc = MAIN_PC_BYTE;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 3)); // PCMSK0 = PB3
        let (w1, w2) = encode_sts(0x6B, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, encode_ldi(16, 1)); // PCICR = PCIE0
        let (w1, w2) = encode_sts(0x68, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, 0x9478); // SEI
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF);

        // Sentinel ISR — should NOT run.
        let vec_byte = (crate::extint::PCINT0_VECT * 2 * 2) as usize;
        sys.load_flash(vec_byte, &encode_ldi(20, 0xCA).to_le_bytes());
        let (w1, w2) = encode_sts(0x0261, 20);
        sys.load_flash(vec_byte + 2, &w1.to_le_bytes());
        sys.load_flash(vec_byte + 4, &w2.to_le_bytes());
        sys.load_flash(vec_byte + 6, &0x9518u16.to_le_bytes());

        // Reset RJMP + 5 setup instructions.
        for _ in 0..(1 + 5) {
            sys.step_one();
        }
        sys.gpio
            .portb
            .set_pin_input(sys.gpio.portb.pin_input() ^ 1 << 4);
        for _ in 0..40 {
            sys.step_one();
        }
        assert!(
            sys.bus.peek_u8(0x0261) != Some(0xCA),
            "unmasked pin must not trigger PCINT0"
        );
        assert_eq!(sys.cpu.pc, spin_pc);
    }

    #[test]
    fn int0_priority_higher_than_timer0() {
        // Both INT0 (vector 1) and TIMER0_OVF (vector 16) become pending at
        // the same step — INT0 must win because it has the lower vector
        // number. We verify by observing which ISR sentinel lands first.
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        sys.gpio.portd.set_pin_input(0xFF); // PD2 high
        install_reset_jump(&mut sys);

        let mut pc = MAIN_PC_BYTE;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        // ISC0=10 falling; clear EIFR; enable EIMSK; then SEI.
        emit(&mut sys, &mut pc, encode_ldi(16, 0b10));
        let (w1, w2) = encode_sts(0x69, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, encode_ldi(16, 0x03));
        let (w1, w2) = encode_sts(0x3C, 16); // EIFR
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, encode_ldi(16, 1));
        let (w1, w2) = encode_sts(0x3D, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, 0x9478); // SEI
        // Spin.
        emit(&mut sys, &mut pc, 0xCFFF);

        // INT0 ISR writes 0x01 to 0x0270 then RETI.
        let int0_vec = (crate::extint::INT0_VECT * 2 * 2) as usize;
        sys.load_flash(int0_vec, &encode_ldi(20, 0x01).to_le_bytes());
        let (w1, w2) = encode_sts(0x0270, 20);
        sys.load_flash(int0_vec + 2, &w1.to_le_bytes());
        sys.load_flash(int0_vec + 4, &w2.to_le_bytes());
        sys.load_flash(int0_vec + 6, &0x9518u16.to_le_bytes());

        // TIMER0_OVF ISR writes 0x02 to 0x0270 then RETI (will overwrite if
        // it runs second; we check the *first* observed sentinel below).
        let t0_vec = (crate::timer::TIMER0_OVF_VECT * 2 * 2) as usize;
        sys.load_flash(t0_vec, &encode_ldi(20, 0x02).to_le_bytes());
        let (w1, w2) = encode_sts(0x0270, 20);
        sys.load_flash(t0_vec + 2, &w1.to_le_bytes());
        sys.load_flash(t0_vec + 4, &w2.to_le_bytes());
        sys.load_flash(t0_vec + 6, &0x9518u16.to_le_bytes());

        // Set up TIMER0 OVF: enable TOIE0 and start prescaler /1, with TCNT
        // pre-loaded to 0xFF so it overflows on the next tick.
        // Run reset RJMP + 9 setup instructions (LDI/STS ×3 + SEI).
        for _ in 0..(1 + 9) {
            sys.step_one();
        }
        sys.timer0
            .io_write(crate::timer::TimerBase::Timer0, 0x6E, 1); // TIMSK0 = TOIE0
        sys.timer0.tcnt = 0xFF;
        sys.timer0
            .io_write(crate::timer::TimerBase::Timer0, 0x45, 1); // TCCR0B = CS=001

        // Now drive a falling edge on PD2 so INT0 latches at the same time
        // that TIMER0 will overflow on the next tick.
        drive_pd_bit(&mut sys, 2, false);

        // Track which sentinel is observed first.
        let mut first_seen: Option<u8> = None;
        for _ in 0..60 {
            sys.step_one();
            if first_seen.is_none()
                && let Some(v) = sys.bus.peek_u8(0x0270)
                && (v == 0x01 || v == 0x02)
            {
                first_seen = Some(v);
            }
        }
        assert_eq!(
            first_seen,
            Some(0x01),
            "INT0 (vector 1) must be serviced before TIMER0_OVF (vector 16)"
        );
    }

    #[test]
    fn pcint0_sees_a_change_of_an_output_after_three_clocks() {
        // Regression: when firmware drives a PCINT-enabled pin via OUT/STS
        // PORTx (or DDRx), the resulting edge must be visible to PCINT in the
        // same instruction step — i.e. PCIF0 must be set by the time
        // `check_interrupts()` runs at the end of `step_one()`. The earlier
        // implementation observed extint pins *before* syncing the bus into
        // GPIO, so a self-driven edge was delayed by one instruction.
        let mut sys = Atmega328pSystem::new();
        sys.cpu.sp = 0x08FF;
        install_reset_jump(&mut sys);

        // Set DDRB=0xFF (all output), PORTB=0x00 directly so the initial
        // pre-snapshot inside observe_extint_pins matches a stable "all-low"
        // state. Enable PCMSK0=PB3, PCICR=PCIE0, clear PCIFR; do NOT enable
        // SEI — we only want to assert that PCIF0 latches in the same step
        // as the OUT, independent of ISR entry.
        sys.gpio.portb.set_ddr(0xFF);
        sys.gpio.portb.set_port(0x00);
        sys.gpio.portb.set_pin_input(0x00);
        // Prime the extint snapshot with the current pin levels so the first
        // observe call after configuration won't fabricate an edge from the
        // default "no previous sample" state.
        sys.extint.observe_ports(
            sys.gpio.portb.read_pin(),
            sys.gpio.portc.read_pin(),
            sys.gpio.portd.read_pin(),
        );

        let mut pc = MAIN_PC_BYTE;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        // STS PCMSK0(0x6B) = 1<<3 (enable PCINT on PB3 only).
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 3));
        let (w1, w2) = encode_sts(0x6B, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // STS PCICR(0x68) = 1 (enable PCIE0).
        emit(&mut sys, &mut pc, encode_ldi(16, 1));
        let (w1, w2) = encode_sts(0x68, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // STS PCIFR(0x3B) = 0x07 (clear any spurious flags from configuration).
        emit(&mut sys, &mut pc, encode_ldi(16, 0x07));
        let (w1, w2) = encode_sts(0x3B, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, 1<<3 (preload PB3-high value for the next OUT).
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 3));
        // OUT PORTB(0x05), R16 — the self-driven edge under test.
        // OUT A, Rr → 1011_1AAr_rrrr_AAAA, A=0x05, Rr=16
        emit(&mut sys, &mut pc, 0xB905);
        for _ in 0..3 {
            emit(&mut sys, &mut pc, 0); // NOP
        }

        // Run reset RJMP + first 7 setup instructions (LDI/STS PCMSK0,
        // LDI/STS PCICR, LDI/STS PCIFR, LDI for the OUT value), leaving the
        // OUT PORTB,R16 as the very next instruction.
        for _ in 0..(1 + 7) {
            sys.step_one();
        }
        assert!(
            !sys.extint.pcint_pending(0),
            "PCIF0 should be clear before the OUT instruction (sanity)"
        );

        // OUT drives PB3 high, and PCIF0 follows after the three clocks of figure 13-1.
        sys.step_one();
        assert_eq!(sys.gpio.portb.port(), 1 << 3, "OUT PORTB must update PORTB");
        for _ in 0..2 {
            sys.step_one();
            assert!(!sys.extint.pcint_pending(0));
        }
        sys.step_one();
        assert!(sys.extint.pcint_pending(0));
    }

    /// Helper: enable a tiny WDT timeout (16 cycles) for fast tests.
    fn fast_wdt_timeouts(sys: &mut Atmega328pSystem) {
        for i in 0..16 {
            sys.wdt.set_timeout_cycles(i, 16);
        }
    }

    #[test]
    fn wdr_instruction_resets_countdown_via_bus() {
        // Firmware: arm WDT in interrupt mode (no timed sequence needed for WDIE),
        // run a few cycles, then execute WDR — countdown should jump back to the
        // configured period.
        let mut sys = Atmega328pSystem::new();
        fast_wdt_timeouts(&mut sys);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        // LDI R16, (1<<WDIE) = 0x40 ; STS WDTCSR(0x60), R16
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 6));
        let (w1, w2) = encode_sts(0x60, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // A few NOPs to bleed countdown.
        for _ in 0..4 {
            emit(&mut sys, &mut pc, 0x0000);
        }
        // WDR (0x95A8)
        emit(&mut sys, &mut pc, 0x95A8);
        // Spin.
        emit(&mut sys, &mut pc, 0xCFFF);

        // Run LDI + STS to arm.
        sys.step_one();
        sys.step_one();
        assert_eq!(sys.wdt.countdown(), 16, "armed by STS WDIE");

        // Bleed 4 NOPs (1 cycle each).
        for _ in 0..4 {
            sys.step_one();
        }
        assert!(
            sys.wdt.countdown() < 16,
            "countdown advanced (now {})",
            sys.wdt.countdown()
        );

        // Execute WDR.
        sys.step_one();
        assert_eq!(sys.wdt.countdown(), 16, "WDR re-armed countdown to 16");
    }

    #[test]
    fn wdt_interrupt_fires_on_timeout() {
        // Arm interrupt mode with SEI; the WDT_vect ISR (vector 6, word 0x0C)
        // writes a sentinel into SRAM.
        let mut sys = Atmega328pSystem::new();
        fast_wdt_timeouts(&mut sys);
        sys.cpu.sp = 0x08FF;

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, 0x9478); // SEI
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 6)); // WDIE
        let (w1, w2) = encode_sts(0x60, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        let spin_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF); // RJMP -1

        // ISR at WDT_VECT * 2: LDI R20, 0xC9 ; STS 0x0230, R20 ; RETI.
        let vec_word = (crate::watchdog::WDT_VECT * 2) as usize;
        let vec_byte = vec_word * 2;
        let mut vpc = vec_byte;
        let vemit = |sys: &mut Atmega328pSystem, vpc: &mut usize, w: u16| {
            sys.load_flash(*vpc, &w.to_le_bytes());
            *vpc += 2;
        };
        vemit(&mut sys, &mut vpc, encode_ldi(20, 0xC9));
        let (w1, w2) = encode_sts(0x0230, 20);
        vemit(&mut sys, &mut vpc, w1);
        vemit(&mut sys, &mut vpc, w2);
        vemit(&mut sys, &mut vpc, 0x9518); // RETI

        // Walk forward until we see the ISR entry. We stop as soon as the
        // sentinel write is visible so the WDT does not re-fire and trample
        // the spin-loop PC check below.
        let mut entered = false;
        for _ in 0..200 {
            sys.step_one();
            if sys.cpu.pc as usize == vec_word {
                entered = true;
            }
            if entered && sys.bus.peek_u8(0x0230) == Some(0xC9) && sys.cpu.pc == spin_pc {
                break;
            }
        }

        assert!(entered, "execution entered WDT_vect at word {}", vec_word);
        assert_eq!(
            sys.bus.peek_u8(0x0230),
            Some(0xC9),
            "WDT ISR ran and wrote its sentinel"
        );
        assert_eq!(sys.cpu.pc, spin_pc, "RETI returns to the spin loop");
    }

    #[test]
    fn wdt_system_reset_jumps_to_zero_and_sets_wdrf() {
        // Arm reset mode via the timed sequence, advance enough cycles to time
        // out, and confirm the CPU is reset (PC=0, SREG=0) with MCUSR.WDRF=1.
        let mut sys = Atmega328pSystem::new();
        fast_wdt_timeouts(&mut sys);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        // Arm WDCE|WDE in one write.
        emit(&mut sys, &mut pc, encode_ldi(16, (1 << 4) | (1 << 3)));
        let (w1, w2) = encode_sts(0x60, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // Within 4 cycles: write WDE alone.
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 3));
        let (w1, w2) = encode_sts(0x60, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // Place a marker after the arming sequence so we can confirm the reset
        // jumped us away from this PC.
        let marker_pc = pc as u32 / 2;
        emit(&mut sys, &mut pc, 0xCFFF); // RJMP -1 (spin)

        // Run arming sequence (4 instructions: LDI, STS, LDI, STS).
        for _ in 0..4 {
            sys.step_one();
        }
        assert!(sys.wdt.reset_mode(), "WDT in reset mode");
        // The arming STS itself takes cycles, so countdown has already begun.
        assert!(
            sys.wdt.countdown() > 0 && sys.wdt.countdown() <= 16,
            "countdown armed (now {})",
            sys.wdt.countdown()
        );
        assert_ne!(sys.cpu.pc, 0, "we have advanced past the reset vector");
        let _ = marker_pc;

        // Pump enough cycles for the timeout to elapse.
        // Each NOP/RJMP step advances at least 1 cycle; spin until reset latched.
        let mut reset_seen = false;
        for _ in 0..200 {
            let pc_before = sys.cpu.pc;
            sys.step_one();
            if sys.cpu.pc == 0 && pc_before != 0 {
                reset_seen = true;
                break;
            }
        }
        assert!(reset_seen, "watchdog system reset jumped PC back to 0");
        assert_eq!(sys.cpu.sreg, 0, "SREG cleared on reset");
        assert_eq!(sys.cpu.sp, 0x08FF, "SP restored to RAMEND");
        assert!(
            sys.wdt.mcusr() & (1 << crate::watchdog::MCUSR_WDRF) != 0,
            "MCUSR.WDRF set after watchdog reset"
        );
        // Real hardware leaves WDE=1 after a WDT reset (reset-loop until
        // firmware clears MCUSR.WDRF and then disables WDE).
        assert!(
            sys.wdt.is_armed(),
            "WDT remains armed after reset (WDE forced on)"
        );
        assert!(
            sys.wdt.reset_mode(),
            "WDT still in reset mode after watchdog reset"
        );
    }

    #[test]
    fn wdt_mcusr_readable_via_bus() {
        // After a watchdog reset, firmware reads MCUSR to detect the cause.
        let mut sys = Atmega328pSystem::new();
        sys.wdt.set_wdrf();

        // LDS R18, MCUSR(0x54)
        let (w1, w2) = encode_lds(18, 0x54);
        sys.load_flash(0, &w1.to_le_bytes());
        sys.load_flash(2, &w2.to_le_bytes());

        sys.step_one();
        assert_eq!(
            sys.cpu.r[18] & (1 << crate::watchdog::MCUSR_WDRF),
            1 << crate::watchdog::MCUSR_WDRF,
            "MCUSR.WDRF visible to firmware"
        );

        // Firmware clears MCUSR by writing 0.
        let mut pc = 4usize;
        sys.load_flash(pc, &encode_ldi(16, 0).to_le_bytes());
        pc += 2;
        let (w1, w2) = encode_sts(0x54, 16);
        sys.load_flash(pc, &w1.to_le_bytes());
        sys.load_flash(pc + 2, &w2.to_le_bytes());

        sys.step_one(); // LDI
        sys.step_one(); // STS MCUSR, 0
        assert_eq!(sys.wdt.mcusr(), 0, "MCUSR cleared by firmware");
    }

    #[test]
    fn firmware_sets_wde_freely_but_clears_it_by_the_timed_sequence() {
        let mut sys = Atmega328pSystem::new();
        fast_wdt_timeouts(&mut sys);

        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        for value in [1 << 3, 0] {
            emit(&mut sys, &mut pc, encode_ldi(16, value));
            let (w1, w2) = encode_sts(0x60, 16);
            emit(&mut sys, &mut pc, w1);
            emit(&mut sys, &mut pc, w2);
        }
        for step in ["set", "clear without WDCE"] {
            sys.step_one();
            sys.step_one();
            assert!(sys.wdt.is_armed(), "{step}");
        }
    }

    /// WDR executed in the same step as a WDT tick that would have timed
    /// out must NOT cause a system reset on this step. Real hardware feeds the
    /// dog inside the instruction's execution, so the timeout cannot occur on a
    /// cycle where WDR also runs. We model this by having `wdr_reset()` also
    /// clear any latched `pending_reset` from the same step.
    #[test]
    fn wdr_clears_pending_reset_latched_in_same_step() {
        let mut sys = Atmega328pSystem::new();
        fast_wdt_timeouts(&mut sys);

        // Drive countdown to exactly 1 so the next tick would time out.
        // Arm in reset mode (timed sequence).
        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        // LDI R16, WDCE|WDE ; STS WDTCSR, R16
        emit(&mut sys, &mut pc, encode_ldi(16, (1 << 4) | (1 << 3)));
        let (w1, w2) = encode_sts(0x60, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // LDI R16, WDE ; STS WDTCSR, R16
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 3));
        let (w1, w2) = encode_sts(0x60, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        // WDR (0x95A8)
        emit(&mut sys, &mut pc, 0x95A8);
        // RJMP -1 spin.
        emit(&mut sys, &mut pc, 0xCFFF);

        // Run 4 instructions to arm.
        for _ in 0..4 {
            sys.step_one();
        }
        assert!(sys.wdt.reset_mode(), "armed in reset mode");
        // Force the countdown to 1 so the next tick (the WDR step) would time
        // out if the dog were not fed first.
        sys.wdt.set_countdown_for_test(1);

        // Execute WDR. The step will tick the WDT once, which would naively
        // latch pending_reset. WDR must consume/clear that pending reset.
        let pc_before_wdr = sys.cpu.pc;
        sys.step_one();
        assert_ne!(
            sys.cpu.pc, 0,
            "WDR step must not cause reset; PC was {:#x} before, {:#x} after",
            pc_before_wdr, sys.cpu.pc
        );
        assert_eq!(
            sys.wdt.mcusr() & (1 << crate::watchdog::MCUSR_WDRF),
            0,
            "MCUSR.WDRF must not be set when WDR fed the dog in the same step"
        );
        // Countdown must have been reloaded to the full period.
        assert_eq!(sys.wdt.countdown(), 16, "WDR reloaded countdown");

        // Sanity: stepping the RJMP-1 loop long enough must eventually reset
        // once the new period elapses without further WDRs.
        let mut reset_seen = false;
        for _ in 0..200 {
            let pc_before = sys.cpu.pc;
            sys.step_one();
            if sys.cpu.pc == 0 && pc_before != 0 {
                reset_seen = true;
                break;
            }
        }
        assert!(
            reset_seen,
            "reset still fires after the WDR re-armed period"
        );
    }

    /// After a watchdog system reset, MCUSR.WDRF must remain set and WDE
    /// must be forced ON until firmware clears WDRF and then clears WDE. WDIE
    /// must be cleared so the next timeout fires the reset path (reset loop).
    #[test]
    fn wdt_reset_preserves_wde_and_wdrf_after_reset() {
        let mut sys = Atmega328pSystem::new();
        fast_wdt_timeouts(&mut sys);
        sys.cpu.pc = 0x100;
        sys.wdt.force_pending_reset_for_test();
        sys.wdt_system_reset();

        assert_eq!(sys.cpu.pc, 0, "PC reset to 0");
        assert!(
            sys.wdt.mcusr() & (1 << crate::watchdog::MCUSR_WDRF) != 0,
            "MCUSR.WDRF=1 after watchdog reset"
        );
        assert!(
            sys.wdt.wdtcsr() & (1 << crate::watchdog::WDE) != 0,
            "WDE=1 after watchdog reset (reset loop until firmware clears WDRF and disables)"
        );
        assert_eq!(
            sys.wdt.wdtcsr() & (1 << crate::watchdog::WDIE),
            0,
            "WDIE=0 after watchdog reset"
        );
        assert_eq!(
            sys.wdt.wdtcsr() & (1 << crate::watchdog::WDIF),
            0,
            "WDIF=0 after watchdog reset"
        );
        assert!(sys.wdt.is_armed(), "WDT still armed after reset");
        assert!(sys.wdt.reset_mode(), "still in reset mode after reset");
        assert!(
            sys.wdt.countdown() > 0,
            "countdown reloaded after reset (was {})",
            sys.wdt.countdown()
        );
    }

    /// If firmware does nothing after a WDT reset, the watchdog keeps
    /// running with WDE=1 and times out again — the canonical "watchdog reset
    /// loop". Verify that a fresh timeout reaches `pending_reset` even after a
    /// reset, since the peripheral is no longer wiped to defaults.
    #[test]
    fn wdt_reset_loop_when_firmware_does_not_clear_mcusr() {
        let mut sys = Atmega328pSystem::new();
        fast_wdt_timeouts(&mut sys);

        // Arm in reset mode and let it fire once.
        let mut pc = 0usize;
        let emit = |sys: &mut Atmega328pSystem, pc: &mut usize, w: u16| {
            sys.load_flash(*pc, &w.to_le_bytes());
            *pc += 2;
        };
        emit(&mut sys, &mut pc, encode_ldi(16, (1 << 4) | (1 << 3)));
        let (w1, w2) = encode_sts(0x60, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, encode_ldi(16, 1 << 3));
        let (w1, w2) = encode_sts(0x60, 16);
        emit(&mut sys, &mut pc, w1);
        emit(&mut sys, &mut pc, w2);
        emit(&mut sys, &mut pc, 0xCFFF); // RJMP -1

        // The reset vector (PC=0) is the LDI from above. The firmware never
        // touches MCUSR, so after the reset the WDT must still be running and
        // a second timeout must occur.
        let mut first_reset_tick = None;
        let mut second_reset_tick = None;
        for _ in 0..1000 {
            sys.run_until(Tick(sys.current_tick.0 + u64::from(sys.reset_remaining())));
            let pc_before = sys.cpu.pc;
            sys.step_one();
            if sys.cpu.pc == 0 && pc_before != 0 {
                if first_reset_tick.is_none() {
                    first_reset_tick = Some(sys.current_tick.0);
                } else {
                    second_reset_tick = Some(sys.current_tick.0);
                    break;
                }
            }
        }
        assert!(first_reset_tick.is_some(), "first watchdog reset fires");
        assert!(
            second_reset_tick.is_some(),
            "second reset fires because WDE/WDRF survived the first reset"
        );
    }

    /// When a watchdog reset is pending in the same step as another IRQ
    /// (e.g. Timer0 OVF), the reset must preempt the IRQ. We must NOT push a
    /// return address onto the stack nor clear the timer's interrupt flag.
    #[test]
    fn wdt_reset_preempts_pending_irq() {
        let mut sys = Atmega328pSystem::new();
        fast_wdt_timeouts(&mut sys);
        sys.cpu.sp = 0x08FF;
        // Place a sentinel into SRAM where the IRQ entry would push the return
        // PC (SP and SP-1). If reset preempts the IRQ, these stay untouched.
        use mimop::bus::BusAccessor;
        sys.bus.write8(&AvrBusCtx, 0x08FF, 0xAA).unwrap();
        sys.bus.write8(&AvrBusCtx, 0x08FE, 0xBB).unwrap();

        // Set SREG.I so an IRQ would be taken if not for the reset.
        sys.cpu.set_flag(crate::cpu::state::SREG_I, true);

        // Force a Timer0 OVF pending IRQ: TOIE=1, TOV=1.
        sys.timer0.timsk = 1 << 0; // TOIE
        sys.timer0.tifr = 1 << 0; // TOV
        assert!(sys.timer0.pending_irq().is_some(), "timer0 IRQ pending");

        sys.wdt.force_pending_reset_for_test();

        // Put any instruction at the current PC so step_one() can run; we use a
        // NOP, then the step finishes by checking IRQ/reset.
        sys.cpu.pc = 0x100;
        sys.load_flash(0x200, &0x0000u16.to_le_bytes());

        sys.step_one();

        assert_eq!(
            sys.cpu.pc, 0,
            "watchdog reset preempts IRQ — PC jumps to reset vector, not IRQ vector"
        );
        assert_eq!(
            sys.cpu.sp, 0x08FF,
            "SP must NOT have decremented (no IRQ stack frame)"
        );
        assert_eq!(
            sys.bus.peek_u8(0x08FF),
            Some(0xAA),
            "stack sentinel preserved — no IRQ push happened"
        );
        assert_eq!(
            sys.bus.peek_u8(0x08FE),
            Some(0xBB),
            "stack sentinel preserved — no IRQ push happened"
        );
        assert_eq!(
            sys.timer0.tifr, 0,
            "reset clears timer flags without entering an ISR"
        );
        assert!(
            sys.wdt.mcusr() & (1 << crate::watchdog::MCUSR_WDRF) != 0,
            "MCUSR.WDRF set by reset path"
        );
    }
}

#[cfg(test)]
mod sleep_tests;

mod sleep;
pub use sleep::SleepMode;
pub(crate) use sleep::{Clocks, Power, frozen};

#[cfg(test)]
mod clock_tests;
