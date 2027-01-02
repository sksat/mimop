use super::*;

pub(crate) const UNO_HZ: u32 = 16_000_000;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Clock {
    low: u8,
    source: u32,
    shift: u8,
    unlock: u64,
    startup: u32,
    reset_us: u32,
    pub(super) reset_left: u32,
}

impl Default for Clock {
    fn default() -> Self {
        Self::decode(0xff).unwrap()
    }
}
impl Clock {
    fn decode(low: u8) -> Result<Self, &'static str> {
        let sut = usize::from(low >> 4 & 3);
        let sel = low & 15;
        // DS40002061B Tables 9-4, 9-6, 9-12 and 9-14 at 5 V.
        let (source, startup, reset_us) = match sel {
            0 => return Err("CKSEL external clock is not connected on UNO"),
            1 => return Err("reserved CKSEL"),
            2 | 3 if sut == 3 => return Err("reserved SUT for internal oscillator"),
            2 => (8_000_000, 6, [0, 4100, 65000][sut]),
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
            && Self::decode(self.low).is_ok_and(|c| {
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
        let mut clock = match Clock::decode(f.low) {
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
        self.gpio.portb.clko = self.clock_output();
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
            self.eeprom.retime(old, hz);
            self.flash_controller.retime(self.current_tick.0, old, hz);
        }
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
        let n = u64::from(self.reset_remaining()).min(limit - self.current_tick.0);
        self.current_tick.0 += n;
        self.power.clock.reset_left -= n as u32;
        self.power.paused = self.reset_remaining() != 0;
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
