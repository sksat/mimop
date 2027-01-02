use super::*;
use crate::flash_controller::OSCCAL_CALIBRATION;

pub(crate) const UNO_HZ: u32 = 16_000_000;

/// Typical frequency of the calibrated RC oscillator at 25 °C in kHz, for every 16th value of
/// OSCCAL (figure 31-370). Bit 7 selects one of two overlapping ranges.
const RC_KHZ: [[u32; 9]; 2] = [
    [4200, 4550, 4900, 5350, 5850, 6450, 7200, 8100, 9370],
    [6300, 6730, 7250, 7914, 8602, 9480, 10600, 11900, 13390],
];

/// Frequency of the calibrated RC oscillator for a value of OSCCAL.
pub(crate) fn rc_hz(osccal: u8) -> u32 {
    let range = RC_KHZ[usize::from(osccal >> 7)];
    let (step, rest) = (usize::from(osccal >> 4 & 7), u32::from(osccal & 15));
    (range[step] * (16 - rest) + range[step + 1] * rest) * 1000 / 16
}

/// The clocks that decide how many cycles the programming of a memory takes. The calibrated RC
/// oscillator times it, whatever the system clock is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ProgrammingClock {
    system: u32,
    rc: u32,
}

impl Default for ProgrammingClock {
    fn default() -> Self {
        Self {
            system: UNO_HZ,
            rc: rc_hz(OSCCAL_CALIBRATION),
        }
    }
}

impl ProgrammingClock {
    pub(crate) fn valid(self) -> bool {
        self.system != 0 && self.rc != 0
    }
    /// `cycles` of `old` in cycles of this clock.
    pub(crate) fn rescale(self, cycles: u64, old: Self) -> u64 {
        if self == old {
            return cycles;
        }
        let scaled = u128::from(cycles) * u128::from(self.system) * u128::from(old.rc);
        scaled.div_ceil(u128::from(old.system) * u128::from(self.rc)) as u64
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Clock {
    low: u8,
    /// Frequency of the calibrated RC oscillator.
    rc: u32,
    source: u32,
    shift: u8,
    unlock: u64,
    startup: u32,
    reset_us: u32,
    pub(super) reset_left: u32,
}

impl Default for Clock {
    fn default() -> Self {
        Self::decode(0xff, rc_hz(OSCCAL_CALIBRATION)).unwrap()
    }
}
impl Clock {
    fn decode(low: u8, rc: u32) -> Result<Self, &'static str> {
        let sut = usize::from(low >> 4 & 3);
        let sel = low & 15;
        // DS40002061B Tables 9-4, 9-6, 9-12 and 9-14 at 5 V.
        let (source, startup, reset_us) = match sel {
            0 => return Err("CKSEL external clock is not connected on UNO"),
            1 => return Err("reserved CKSEL"),
            2 | 3 if sut == 3 => return Err("reserved SUT for internal oscillator"),
            2 => (rc, 6, [0, 4100, 65000][sut]),
            3 => (128_000, 6, [0, 4000, 64000][sut]),
            4 | 5 => return Err("CKSEL low frequency crystal is not connected on UNO"),
            8..=13 => return Err("CKSEL frequency range excludes the UNO 16 MHz resonator"),
            _ => {
                let i = usize::from(sel & 1) * 4 + sut;
                (
                    UNO_HZ,
                    [258, 258, 1024, 1024, 1024, 16384, 16384, 16384][i],
                    [4100, 65000, 0, 4100, 65000, 0, 4100, 65000][i],
                )
            }
        };
        Ok(Self {
            low,
            rc,
            source,
            shift: if low & 128 == 0 { 3 } else { 0 },
            unlock: 0,
            startup,
            reset_us,
            reset_left: 0,
        })
    }
    pub(super) fn valid(self) -> bool {
        self.shift <= 8
            && (4_000_000..14_000_000).contains(&self.rc)
            && Self::decode(self.low, self.rc).is_ok_and(|c| {
                (c.source, c.startup, c.reset_us) == (self.source, self.startup, self.reset_us)
            })
    }
    pub(super) fn register(self, now: u64) -> u8 {
        self.shift | if now < self.unlock { 128 } else { 0 }
    }
    pub(super) fn wake(self) -> u64 {
        u64::from(self.startup.div_ceil(1 << self.shift))
    }
}

impl Atmega328pSystem {
    pub fn sys_clk_hz(&self) -> u32 {
        self.power.clock.source >> self.power.clock.shift
    }
    pub fn clock_output(&self) -> bool {
        self.power.clock.low & 64 == 0
    }
    pub fn bod_level_mv(&self) -> Option<u16> {
        match self.flash_controller.fuses.extended & 7 {
            4 => Some(4300),
            5 => Some(2700),
            6 => Some(1800),
            _ => None,
        }
    }
    pub fn reset_remaining(&self) -> u32 {
        self.power.clock.reset_left
    }

    pub(crate) fn init_clock(&mut self, old: u32, reset: bool) {
        let f = self.flash_controller.fuses;
        if matches!(f.low & 15, 4 | 5) && self.errata().has(crate::errata::OSC32K) {
            self.halted = true;
            self.halt_reason =
                Some("ATMEGA328P-OSC32K: 32 kHz crystal cannot start the CPU".into());
            return;
        }
        let mut clock = match Clock::decode(f.low, rc_hz(OSCCAL_CALIBRATION)) {
            Ok(clock) if f.extended & 7 >= 4 => clock,
            res => {
                self.halted = true;
                self.halt_reason = Some(res.err().unwrap_or("reserved BODLEVEL").into());
                return;
            }
        };
        if reset {
            let us = if f.high & 128 == 0 && clock.reset_us == 0 && matches!(f.low & 15, 2 | 3) {
                4100
            } else {
                clock.reset_us
            };
            let cycles = u64::from(clock.source) * u64::from(us) / 1_000_000;
            clock.reset_left = (cycles as u32 + clock.startup + 14).div_ceil(1 << clock.shift);
        }
        self.power.clock = clock;
        self.retime(old);
        self.power.paused = reset;
        self.gpio.portb.set_clock_output(self.clock_output());
        self.gpio.portb.set_dedicated(match f.low & 15 {
            0 => 1 << 6,
            2 | 3 => 0,
            _ => 3 << 6,
        });
        // PORTC has seven pins, and PC6 is RESET unless RSTDISBL is programmed.
        self.gpio
            .portc
            .set_dedicated(1 << 7 | (f.high & 1 << 7) >> 1);
        self.wdt.set_always_on(f.high & 1 << 4 == 0);
    }
    fn retime(&mut self, old: u32) {
        let hz = self.sys_clk_hz();
        self.usart0.set_clock(hz);
        self.twi.set_clock(hz);
        self.spi.set_clock(hz);
        self.timer2.set_clock(hz);
        if old != hz {
            self.wdt.retime(old, hz);
        }
        let timing = ProgrammingClock {
            system: hz,
            rc: self.power.clock.rc,
        };
        self.eeprom.retime(timing);
        self.flash_controller.retime(self.current_tick.0, timing);
    }
    pub(super) fn write_osccal(&mut self, value: u8) {
        let old = self.sys_clk_hz();
        let clock = &mut self.power.clock;
        clock.rc = rc_hz(value);
        if clock.low & 15 == 2 {
            clock.source = clock.rc;
        }
        if clock.rc > 8_800_000 {
            eprintln!(
                "warning: OSCCAL sets the RC oscillator to {:.1} MHz. EEPROM and flash writes may fail above 8.8 MHz",
                f64::from(clock.rc) / 1e6
            );
        }
        self.retime(old);
    }
    pub(super) fn write_clkpr(&mut self, value: u8) {
        let now = self.current_tick.0;
        let old = self.sys_clk_hz();
        let c = &mut self.power.clock;
        if value == 128 {
            if c.unlock == 0 || now > c.unlock {
                c.unlock = now.saturating_add(4);
            }
        } else if value & 128 == 0 && c.unlock != 0 && now <= c.unlock {
            c.unlock = 0;
            if value & 15 > 8 {
                self.halted = true;
                self.halt_reason = Some("reserved CLKPR divider".into());
                return;
            }
            c.shift = value & 15;
            self.retime(old);
        }
    }
    #[cold]
    pub(super) fn advance_reset(&mut self, limit: u64) {
        let mut n = limit - self.current_tick.0;
        // The start-up time begins when the supply is high enough.
        if !self.power.supply.is_low() {
            n = n.min(self.reset_remaining().into());
            self.power.clock.reset_left -= n as u32;
            self.power.paused = self.reset_remaining() != 0;
        }
        self.current_tick.0 += n;
        self.eeprom.advance(n);
        self.flash_controller
            .advance(self.current_tick.0, &mut self.flash);
        self.twi.advance(n, self.twi_bus.as_mut());
        if !self.spi.tick_idle() {
            self.advance_spi(n, false);
        }
    }
}

pub(crate) fn rescale(n: u64, old: u32, hz: u32) -> u64 {
    (n * u64::from(hz)).div_ceil(u64::from(old))
}
