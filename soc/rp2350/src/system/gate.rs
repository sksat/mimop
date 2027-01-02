//! RP2350 §§6.5.1–2 and 8.1.3.5. The high word starts at SPI0.
use super::*;
pub const ADC: u64 = 3 << 2;
pub const BUSFABRIC: u64 = 1 << 6;
pub const DMA: u64 = 1 << 7;
pub const HSTX: u64 = 3 << 9;
pub const I2C0: u64 = 1 << 11;
pub const I2C1: u64 = 1 << 12;
pub const PIO0: u64 = 1 << 18;
pub const PIO1: u64 = 1 << 19;
pub const PIO2: u64 = 1 << 20;
/// The clock of the OTP registers and the SBPI bridge. Bit 16 is the bus interface.
pub const REF_OTP: u64 = 1 << 15;
pub const POWMAN: u64 = 3 << 23;
pub const PWM: u64 = 1 << 25;
pub const SHA: u64 = 1 << 30;
pub const SPI0: u64 = 3 << 32;
pub const SPI1: u64 = 3 << 34;
pub const REF_TICKS: u64 = 1 << 49;
pub const REF_POWMAN: u64 = 1 << 23;
pub const TIMER0: u64 = 1 << 51;
pub const TIMER1: u64 = 1 << 52;
pub const TRNG: u64 = 1 << 53;
pub const UART0: u64 = 3 << 54;
pub const UART1: u64 = 3 << 56;
pub const USB: u64 = 3 << 58;
/// The load counter takes its tick from clk_ref and runs from clk_sys (§12.9).
pub const WATCHDOG: u64 = 1 << 60;
pub const SERIAL: mimop_rp_common::clock_gates::SerialGates =
    mimop_rp_common::clock_gates::SerialGates {
        spi: [SPI0, SPI1],
        i2c: [I2C0, I2C1],
        usb: USB,
    };
/// Blocks whose absence can also stop an instruction fetch or a quiet bus access.
pub const INFRA: u64 = BUSFABRIC
    | 1 << 0
    | 1 << 1
    | 1 << 4
    | 1 << 5
    | 1 << 8
    | 1 << 13
    | 1 << 16
    | 1 << 17
    | 1 << 21
    | 1 << 22
    | 1 << 26
    | 1 << 27
    | 1 << 28
    | 1 << 29
    | 1 << 31
    | 1 << 36
    | 1 << 37
    | 1 << 38
    | 1 << 39
    | 1 << 40
    | 1 << 41
    | 1 << 42
    | 1 << 43
    | 1 << 44
    | 1 << 45
    | 1 << 46
    | 1 << 47
    | 1 << 48
    | 1 << 61
    | 1 << 62;
const NO_GATE: u8 = 64;
/// The PSM stages from OTP to ACCESSCTRL, as clock gates. PSM_READY resets no block.
pub const STAGES: [u8; 22] = [
    16, 28, 62, 26, 0, NO_GATE, 6, 27, 4, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 61, 31, 1,
];
#[cold]
pub fn infra(address: u32) -> u64 {
    let bit = match address >> 28 {
        0 => 27,
        1 => 61,
        2 => match mimop_rp_common::busctrl::sram_bank::<true>(address) {
            Some(b) => 36 + b,
            None => return BUSFABRIC,
        },
        // The processors reach SIO without the fabric (§2.1).
        13 => return 1 << 31,
        14 => return 0,
        _ => match io_address(address) & !0x3fff {
            0x40000000 => 47,
            0x40008000 => 46,
            0x40010000 => 0,
            0x40018000 => 29,
            0x40020000 => 26,
            0x40028000 => 13,
            0x40030000 => 13,
            0x40038000 => 17,
            0x40040000 => 17,
            0x40048000 => 62,
            0x40050000 => 21,
            0x40058000 => 22,
            0x40060000 => 1,
            0x40068000 => 5,
            0x400c8000 => 61,
            0x400d0000 => 61,
            0x400e0000 => 4,
            0x400e8000 => 28,
            0x40120000 | 0x40130000 | 0x40134000 | 0x40138000 | 0x4013c000 => 16,
            0x40158000 => 8,
            0x40160000 => 48,
            _ => return BUSFABRIC,
        },
    };
    1 << bit | BUSFABRIC
}
/// The system clock behind a peripheral's registers.
pub fn endpoint(address: u32) -> u64 {
    let bit = match io_address(address) & !0x3fff {
        0x4007_0000 => 55,
        0x4007_8000 => 57,
        0x4008_0000 => 33,
        0x4008_8000 => 35,
        0x4009_0000 => 11,
        0x4009_8000 => 12,
        0x400a_0000 => 3,
        0x400a_8000 => 25,
        0x400b_0000 => 51,
        0x400b_8000 => 52,
        0x400c_0000 | 0x5060_0000 => 10,
        0x400d_8000 => 60,
        0x400f_0000 => 53,
        0x400f_8000 => 30,
        0x4010_0000 => 24,
        0x4010_8000 => 50,
        0x5000_0000 => 7,
        0x5010_0000 | 0x5011_0000 => 58,
        0x5020_0000 => 18,
        0x5030_0000 => 19,
        0x5040_0000 => 20,
        _ => return 0,
    };
    1 << bit
}
impl Peripherals {
    fn defer_gates(&mut self, now: u64, ticks: u64) {
        let off = self.sysctrl.clocks.off;
        let clock = &self.sysctrl.sys_clock;
        let (start, time) = (clock.time(now), clock.span(now, ticks));
        gate::SERIAL.defer(
            off,
            ticks,
            time,
            self.sysctrl.xosc.stable_at(),
            [&mut self.spi0, &mut self.spi1],
            &mut self.spi_bus,
            &mut self.i2c_bus,
            |time| clock.tick(time),
        );
        if off & ADC != 0 {
            self.adc.defer(time);
        }
        if off & PIO0 != 0 {
            self.pio0.defer(ticks);
        }
        if off & PIO1 != 0 {
            self.pio1.defer(ticks);
        }
        if off & PIO2 != 0 {
            self.pio2.defer(ticks);
        }
        if off & UART0 != 0 {
            self.uart0.defer(start, time);
        }
        if off & UART1 != 0 {
            self.uart1.defer(start, time);
        }
        if off & (TIMER0 | REF_TICKS) != 0 {
            self.timer0
                .defer(now - 1, ticks, off & TIMER0 != 0, off & REF_TICKS != 0);
        }
        if off & (TIMER1 | REF_TICKS) != 0 {
            self.timer1
                .defer(now - 1, ticks, off & TIMER1 != 0, off & REF_TICKS != 0);
        }
        if off & REF_TICKS != 0 {
            self.sysctrl.ticks.defer(now - 1, ticks);
        }
        if off & (REF_TICKS | WATCHDOG) != 0 {
            self.sysctrl
                .watchdog
                .defer(now - 1, ticks, off & WATCHDOG != 0, off & REF_TICKS != 0);
        }
        if off & SHA != 0 {
            self.sysctrl.rom.sha.defer(ticks);
        }
        if off & TRNG != 0 {
            self.sysctrl.rom.trng.defer(ticks);
        }
        if off & REF_POWMAN != 0 {
            self.sysctrl.rom.powman.defer(time);
        }
        if off & REF_OTP != 0 {
            self.sysctrl.rom.otp.defer(time);
        }
        if off & (POWMAN | USB | REF_OTP) != 0 {
            self.refresh_irq_poll();
        }
    }
}
impl Rp2350System {
    fn requests_sleep(&self, id: usize) -> bool {
        if !self.is_asleep(id) {
            return false;
        }
        match if id == 0 { &self.core0 } else { &self.core1 } {
            CpuCore::Arm(_) => {
                let scs = if id == 0 { &self.scs0 } else { &self.scs1 };
                scs.eppb_read(8) & 1 == 0 || scs.scr() & 4 != 0
            }
            CpuCore::RiscV(h) => self.wfi_sleeping[id] || h.sleep_state().deepsleep,
        }
    }
    pub(super) fn select_gates(&mut self) {
        let sleep = self.requests_sleep(0)
            && (!self.core1_running || self.requests_sleep(1))
            && !self.dma.has_active_channels();
        self.apply_gates(sleep);
    }
    pub(super) fn apply_gates(&mut self, sleep: bool) {
        let before = self.periph.sysctrl.clocks.off;
        self.periph.sysctrl.clocks.select(sleep);
        self.periph.sysctrl.refresh_bus();
        if (before ^ self.periph.sysctrl.clocks.off) & (USB | TRNG | REF_OTP) != 0 {
            self.periph.schedule_usb(self.current_tick.0);
        }
    }
    pub(super) fn defer_gates(&mut self, n: u64) {
        // Include arrivals on the final tick, as in finish_tick.
        self.periph.defer_gates(self.current_tick.0 - n + 1, n);
        if self.periph.sysctrl.clocks.off & REF_TICKS != 0 {
            let start = self.current_tick.0 - n;
            for scs in [&mut self.scs0, &mut self.scs1] {
                scs.for_each_systick(|systick| systick.defer_reference(start, n));
            }
            self.periph.sio.interrupts.defer_reference(start, n);
            self.periph.refresh_irq_poll();
        }
    }
}

pub(super) fn irq_endpoint(irq: u8) -> u64 {
    match irq {
        8 | 9 => PWM,
        14 => USB,
        15..=20 => PIO0 << ((irq - 15) / 2),
        31 => SPI0,
        32 => SPI1,
        33 => UART0,
        34 => UART1,
        35 => ADC,
        36 => I2C0,
        37 => I2C1,
        38 => REF_OTP,
        39 => TRNG,
        44 | 45 => REF_POWMAN,
        _ => 0,
    }
}
pub(super) fn next_pio(p: &Peripherals, off: u64) -> u64 {
    [&p.pio0, &p.pio1, &p.pio2]
        .into_iter()
        .enumerate()
        .filter(|(i, _)| off & (PIO0 << i) == 0)
        .map(|(_, pio)| pio.next_due_or_max())
        .min()
        .unwrap_or(u64::MAX)
}

impl Rp2350System {
    pub(super) fn gated_window<const ARM: bool>(&mut self, limit: Tick) {
        if let Some((end, _, dma, wired)) = self.window_with::<ARM, true>(limit) {
            if self.periph.sysctrl.clocks.off & PWM == 0 && self.periph.pwm.has_any_enabled() {
                self.periph.pwm.begin_lazy(self.current_tick.0);
            }
            self.run_quiet_cores::<ARM, true>(end, dma);
            self.periph.pwm.end_lazy(self.current_tick.0);
            if wired {
                self.sync_spi_pads();
            }
        }
    }
}

pub(super) fn dreq_endpoint(n: u8) -> u64 {
    match n {
        0..=23 => PIO0 << (n / 8),
        24 | 25 => SPI0,
        26 | 27 => SPI1,
        28 | 29 => UART0,
        30 | 31 => UART1,
        32..=43 => PWM,
        44 | 45 => I2C0,
        46 | 47 => I2C1,
        48 => ADC,
        52 => HSTX,
        54 => SHA,
        _ => 0,
    }
}

// Select the tick tail when firmware programs CLOCKS. The all-on step loop
// retains a single call and never loads or tests a gate mask.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(from = "bool", into = "bool")]
pub(crate) struct Dispatch {
    pub(crate) configured: bool,
    pub(crate) settle: fn(&mut Rp2350System),
}
impl From<bool> for Dispatch {
    fn from(configured: bool) -> Self {
        Self {
            configured,
            settle: if configured {
                Rp2350System::settle_gated
            } else {
                Rp2350System::settle_with::<false>
            },
        }
    }
}
impl From<Dispatch> for bool {
    fn from(dispatch: Dispatch) -> bool {
        dispatch.configured
    }
}
// Snapshots compare the selected gate policy. A restored function can have
// a different address when the compiler emits more than one copy.
impl std::fmt::Debug for Dispatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dispatch")
            .field("configured", &self.configured)
            .finish()
    }
}
impl PartialEq for Dispatch {
    fn eq(&self, other: &Self) -> bool {
        self.configured == other.configured
    }
}
impl Eq for Dispatch {}

#[cfg(test)]
mod tests {
    use super::*;
    // RP2350 §§6.5.1 and 8.1.3.5. Neither an atomic alias nor a subword DMA beat can bypass a stopped endpoint.
    #[test]
    fn disabled_endpoints_reject_dma_access() {
        let mut s = Rp2350System::new();
        for addr in [
            0x4007_0000,
            0x4007_8000,
            0x4008_0000,
            0x4008_8000,
            0x4009_0000,
            0x4009_8000,
            0x400a_0000,
            0x400a_8000,
            0x400b_0000,
            0x400b_8000,
            0x400c_0000,
            0x5060_0000,
            0x400f_0000,
            0x400d_8000,
            0x400f_8000,
            0x4010_0000,
            0x4010_8000,
            0x5000_0000,
            0x5010_0000,
            0x5011_0000,
            0x5020_0000,
            0x5030_0000,
            0x5040_0000,
        ] {
            let bit = endpoint(addr).trailing_zeros();
            let off = 0xac + 4 * (bit / 32);
            s.periph
                .sysctrl
                .clocks
                .write(off, 1 << (bit % 32), WriteKind::Clr, 0);
            assert!(s.periph.sysctrl.clocks.blocked(addr));
            let mut port = s.make_dma_bus();
            assert!(port.read32(addr).is_none());
            assert!(!port.write8(addr, 1));
            assert!(!port.write32(addr + 0x2000, 1));
            s.periph
                .sysctrl
                .clocks
                .write(off, 1 << (bit % 32), WriteKind::Xor, 0);
            assert!(!s.periph.sysctrl.clocks.blocked(addr));
        }
    }
}

#[test]
fn sleepctrl_light_sleep_avoids_five_restart_cycles() {
    // RP2350 Table 371, M33_EPPB SLEEPCTRL.
    for light in [0, 1] {
        let mut s = Rp2350System::new();
        s.scs0.eppb_write(8, light);
        let base = 0x2000_0000;
        s.bus
            .sram_mut()
            .load(base, &[0x20, 0xbf, 1, 0x20, 0xfe, 0xe7]);
        let CpuCore::Arm(c) = &mut s.core0 else {
            unreachable!()
        };
        c.reg.set_pc(base);
        assert!(s.step_one());
        assert!(s.is_wfe_sleeping(0));
        s.signal_event(0);
        let mut b = s.fork().unwrap();
        let end = Tick(if light == 0 { 6 } else { 1 });
        while s.current_tick() < end {
            assert!(s.step_one());
        }
        b.run_until(end);
        for sys in [&mut s, &mut b] {
            let CpuCore::Arm(c) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(c.reg.pc(), base + 2);
            assert!(sys.step_one());
            let CpuCore::Arm(c) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(c.reg.r[0], 1);
        }
    }
}

#[test]
fn infrastructure_gates_follow_address_and_bank() {
    // RP2040 §2.15 and RP2350 §8.1, WAKE_EN and SLEEP_EN.
    assert_eq!(infra(0x20000004), 1 << 37 | BUSFABRIC);
    assert_eq!(infra(0x40068000), 1 << 5 | BUSFABRIC);
}

#[test]
fn stopped_sram_does_not_prevent_sleep_skips() {
    // RP2350 §8.1, SLEEP_EN. No bus traffic occurs while both cores wait.
    let mut s = Rp2350System::new();
    s.wfi_sleeping[0] = true;
    s.periph.sysctrl.clocks.off = INFRA;
    s.periph.sysctrl.refresh_bus();
    assert!(s.window_with::<true, true>(Tick(1000)).is_some());
}
