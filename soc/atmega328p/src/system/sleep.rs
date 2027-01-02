use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SleepMode {
    Idle,
    AdcNoiseReduction,
    PowerDown,
    PowerSave,
    Standby,
    ExtendedStandby,
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Power {
    pub(super) clock: clock::Clock,
    pub(crate) supply: supply::Supply,
    // The scheduler can check reset and sleep at one boundary.
    #[serde(skip)]
    pub(super) paused: bool,
    pub(super) smcr: u8,
    pub(super) prr: u8,
    bod_change: u64,
    bod_active: u64,
    mode: Option<SleepMode>,
    pub(super) bod_off: bool,
    ready: Option<u64>,
    wake_vector: Option<u32>,
}

impl Power {
    pub(crate) fn after_reset(supply: supply::Supply) -> Self {
        Self {
            supply,
            ..Default::default()
        }
    }

    pub(super) fn valid_at(&self, now: u64) -> bool {
        self.clock.valid()
            && self.smcr & !15 == 0
            && self.prr & 0x10 == 0
            && self
                .ready
                .is_none_or(|end| self.mode.is_some() && end > now && end - now <= 16384 + 960 + 4)
    }

    pub(super) fn write_bod(&mut self, v: u8, now: u64) {
        if v & 0x60 == 0x60 {
            self.bod_change = now + 4;
        } else if self.bod_change != 0 && now <= self.bod_change {
            self.bod_change = 0;
            self.bod_active = if v & 0x40 != 0 { now + 3 } else { 0 };
        }
    }
}
#[cold]
pub(crate) fn frozen(stopped: u8, addr: u32) -> bool {
    let mask = match addr {
        0x35 | 0x44..=0x48 | 0x6e => TIMER0,
        0x36 | 0x80..=0x8b | 0x6f => TIMER1,
        0x37 | 0xb6 | 0xb0..=0xb4 | 0x70 => TIMER2,
        0x78..=0x7e => ADC,
        0xc0..=0xc6 => USART,
        0x4c..=0x4e => SPI,
        0xb8..=0xbd => TWI,
        _ => 0,
    };
    stopped & mask != 0
}

impl Atmega328pSystem {
    /// Modules whose clock PRR stops. Timer2 keeps running from TOSC (section 10.11.3).
    #[inline(always)]
    pub(super) fn stopped_modules(&self) -> u8 {
        let prr = self.power.prr;
        if prr & TIMER2 != 0 && self.timer2.asynchronous() {
            prr & !TIMER2
        } else {
            prr
        }
    }
    pub(super) fn mcucr(&self) -> u8 {
        let now = self.current_tick.0;
        self.flash_controller.mcucr(now)
            | if now < self.power.bod_change {
                0x60
            } else if now < self.power.bod_active {
                0x40
            } else {
                0
            }
    }
    pub fn sleep_mode(&self) -> Option<SleepMode> {
        self.power.mode
    }
    pub fn wake_vector(&self) -> Option<u32> {
        self.power.wake_vector
    }
}

use SleepMode::*;

const ADC: u8 = 1;
const USART: u8 = 2;
const SPI: u8 = 4;
const TIMER1: u8 = 8;
const TIMER0: u8 = 32;
const TIMER2: u8 = 64;
const TWI: u8 = 128;

#[derive(Clone, Copy)]
pub(crate) struct Clocks {
    stopped: u8,
    io: bool,
    programming_irq: bool,
}
impl Clocks {
    pub(super) fn active(prr: u8) -> Self {
        Self {
            stopped: prr,
            io: true,
            programming_irq: true,
        }
    }
    fn live(self, bit: u8) -> bool {
        self.stopped & bit == 0
    }
    fn sleeping(prr: u8, m: SleepMode, asynchronous: bool) -> Self {
        let running = match m {
            Idle => return Self::active(prr),
            AdcNoiseReduction if asynchronous => ADC | TIMER2,
            AdcNoiseReduction => ADC,
            PowerSave | ExtendedStandby => TIMER2,
            _ => 0,
        };
        Self {
            stopped: prr | !(running | TWI),
            io: false,
            programming_irq: m == AdcNoiseReduction,
        }
    }
}

impl Atmega328pSystem {
    // Vector order also resolves simultaneous wake requests when SREG.I is clear.
    #[inline]
    pub(super) fn priority_irq(&self, c: Clocks) -> Option<(u32, Option<TimerIrq>)> {
        use crate::timer::*;
        if self.extint.int0_pending() && (c.io || self.extint.level_mode(0)) {
            return Some((1, None));
        }
        if self.extint.int1_pending() && (c.io || self.extint.level_mode(1)) {
            return Some((2, None));
        }
        for i in 0..3 {
            if self.extint.pcint_pending(i) {
                return Some((3 + i as u32, None));
            }
        }
        if self.wdt.pending_irq() {
            return Some((6, None));
        }
        if c.live(TIMER2)
            && let Some(i) = self.timer2.pending_irq()
        {
            return Some((timer2_vector(i), Some(i)));
        }
        if c.live(TIMER1)
            && let Some(i) = self.timer1.pending_irq()
        {
            return Some((timer1_vector(i), Some(i)));
        }
        if c.live(TIMER0)
            && let Some(i) = self.timer0.pending_irq()
        {
            return Some((timer0_vector(i), Some(i)));
        }
        if c.live(SPI) && self.spi.pending_irq() {
            return Some((17, None));
        }
        if c.live(USART)
            && let Some(vector) = self.usart0.pending_vector()
        {
            return Some((vector, None));
        }
        if c.live(ADC) && self.adc.pending_irq() {
            return Some((21, None));
        }
        if c.programming_irq && self.eeprom.pending_irq() && !self.flash_controller.enabled() {
            return Some((22, None));
        }
        if c.io && self.ac.pending_irq() {
            return Some((23, None));
        }
        if c.live(TWI)
            && self.twi.pending_irq()
            && (c.io || matches!(self.twi.status(), 0x60 | 0x68 | 0x70 | 0x78 | 0xa8 | 0xb0))
        {
            return Some((24, None));
        }
        if c.programming_irq && self.flash_controller.pending_irq() {
            return Some((25, None));
        }
        None
    }

    pub(super) fn timer_pins(&self) -> bool {
        (self.timer0.tccra | self.timer1.tccra | self.timer2.tccra) & 240 != 0
            || self.timer0.tccrb & 6 == 6
            || self.timer1.tccrb & 6 == 6
            || self.timer2.asynchronous()
    }
    /// Whether something has to see each edge of a transfer.
    #[inline(always)]
    pub(super) fn serial_pins(&self) -> bool {
        let seen = self.pin_edges.is_some();
        !self.spi.tick_idle() && (seen || self.extint.watches_port(0))
            || !self.usart0.tick_idle()
                && (seen || self.extint.watches_port(2) || self.timer0.tccrb & 6 == 6)
    }

    /// Advance a transfer and put its lines on the pins.
    #[inline(never)]
    pub(super) fn advance_spi(&mut self, n: u64, live: bool) {
        self.spi.advance(n, &self.gpio.portb, live);
        self.gpio.portb.connect(self.spi.pins());
    }

    #[inline]
    pub(super) fn advance_usart(&mut self, n: u64) {
        if !self.usart0.advance_within_bit(n) {
            self.usart0.advance(n);
            self.gpio.portd.connect(self.usart0.pins());
        }
    }

    /// Show the USART a change of its registers or the pins.
    #[inline]
    pub(crate) fn observe_usart(&mut self) {
        self.gpio.portd.connect(self.usart0.pins());
        self.usart0.observe_pins(&self.gpio);
        self.gpio.portd.connect(self.usart0.pins());
    }

    /// Show the serial interfaces a change of the pins.
    #[inline(always)]
    pub(crate) fn observe_serial(&mut self) {
        if self.spi.uses_pins() {
            self.observe_spi();
        }
        if self.usart0.uses_pins() {
            self.observe_usart();
        }
    }

    /// Show the SPI a change of the pins.
    pub(crate) fn observe_spi(&mut self) {
        self.spi.observe_pins(&self.gpio);
        self.gpio.portb.connect(self.spi.pins());
    }

    pub(super) fn refresh_oc(&mut self) {
        let (m0, v0) = self.timer0.pins();
        let (m1, v1) = self.timer1.pins();
        let (m2, v2) = self.timer2.pins();
        let pb = |a, b| a << 1 | (b & 1) << 3;
        let pd = |a, b| (a & 1) << 6 | (a & 2) << 4 | (b & 2) << 2;
        self.gpio.portb.override_port(pb(m1, m2), pb(v1, v2));
        self.gpio.portd.override_port(pd(m0, m2), pd(v0, v2));
    }
    pub(super) fn pin_deadline(&self, c: Clocks) -> u64 {
        let mut d = u64::MAX;
        let pd = self.gpio.portd.read_pin();
        if c.live(TIMER0) {
            if self.timer0.tccrb & 6 == 6 && self.timer0.wave.unstable(pd & 16 != 0) {
                return 1;
            }
            if self.timer0.tccra & 240 != 0 && self.gpio.portd.ddr() & 96 != 0 {
                d = d.min(self.timer0.next_pin_event());
            }
        }
        if c.live(TIMER1) {
            if self.timer1.tccrb & 6 == 6 && self.timer1.wave.unstable(pd & 32 != 0) {
                return 1;
            }
            if self.timer1.tccra & 240 != 0 && self.gpio.portb.ddr() & 6 != 0 {
                d = d.min(self.timer1.next_pin_event());
            }
        }
        if c.live(TIMER2)
            && (self.timer2.tccra & 240 != 0
                && (self.gpio.portb.ddr() | self.gpio.portd.ddr()) & 8 != 0
                || self.timer2.asynchronous())
        {
            d = d.min(self.timer2.next_pin_event());
        }
        if self.serial_pins() {
            d = d.min(self.spi.next_pin_event(c.live(SPI)));
            if c.live(USART) {
                d = d.min(self.usart0.next_pin_event());
            }
        }
        d
    }
    #[cold]
    pub(super) fn advance_gated(&mut self, mut n: u64, c: Clocks) {
        if !self.timer_pins() && !self.serial_pins() {
            self.advance_domains(n, c);
            return;
        }
        self.refresh_oc();
        while n > 0 {
            let step = n.min(self.pin_deadline(c));
            let old = self.gpio.pads();
            let pd = self.gpio.portd.read_pin();
            if c.live(TIMER0) && self.timer0.tccrb & 6 == 6 {
                self.timer0.external(pd & 16 != 0);
            }
            if c.live(TIMER1) && self.timer1.tccrb & 6 == 6 {
                self.timer1.external(pd & 32 != 0);
            }
            self.advance_domains(step, c);
            self.refresh_oc();
            n -= step;
            let pads = self.gpio.pads();
            if old != pads {
                self.extint
                    .sample(self.gpio.read_pins(), c.io, self.current_tick.0 - n);
                if let Some(edges) = &mut self.pin_edges {
                    edges.push((
                        self.current_tick.0 - n,
                        pads,
                        self.gpio.output_enable_bitmask() as u64,
                    ));
                }
            }
        }
    }
    fn advance_domains(&mut self, n: u64, c: Clocks) {
        if c.io && self.coupled() {
            if c.live(ADC) {
                self.observe_trigger();
            }
            for _ in 0..n {
                if c.live(TIMER0) {
                    self.timer0.tick();
                }
                if c.live(TIMER1) {
                    self.timer1.tick();
                    self.timer1.capture(self.capture_input());
                }
                if c.live(ADC) {
                    self.adc.tick();
                }
                self.ac.tick(
                    self.adc.acme(),
                    self.adc.aden(),
                    self.adc.selected_channel_mv(),
                );
                if c.live(ADC) {
                    self.observe_trigger();
                }
            }
        } else {
            if c.live(TIMER0) {
                self.timer0.advance(n);
            }
            if c.live(TIMER1) {
                self.timer1.advance(n);
            }

            if c.live(ADC) {
                self.adc.advance(n);
            }
            if c.io {
                self.ac.advance(
                    n,
                    self.adc.acme(),
                    self.adc.aden(),
                    self.adc.selected_channel_mv(),
                );
            }
        }
        if c.live(TIMER2) {
            self.timer2.advance(n);
        }
        if !self.spi.tick_idle() {
            self.advance_spi(n, c.live(SPI));
        }
        if c.live(TWI) && (c.io || self.twi.external_transfer()) {
            self.twi.advance(n, self.twi_bus.as_mut());
        }
        if c.live(USART) && !self.usart0.tick_idle() {
            self.advance_usart(n);
        }
        self.eeprom.advance(n);
        self.wdt.advance(n);
        self.flash_controller
            .advance(self.current_tick.0, &mut self.flash);
    }

    #[cold]
    pub(super) fn enter_sleep(&mut self) {
        self.observe_extint_pins();
        if self.wdt.take_pending_reset() {
            self.wdt_system_reset();
            return;
        }
        let m = match self.power.smcr >> 1 {
            0 => Idle,
            1 => AdcNoiseReduction,
            2 => PowerDown,
            3 => PowerSave,
            6 => Standby,
            7 => ExtendedStandby,
            _ => {
                self.halted = true;
                self.halt_reason = Some("Reserved SMCR sleep mode".into());
                return;
            }
        };
        if matches!(m, Standby | ExtendedStandby)
            && matches!(self.flash_controller.fuses.low & 15, 2 | 3)
        {
            self.halted = true;
            self.halt_reason = Some("Standby requires a crystal or resonator".into());
            return;
        }
        if matches!(m, PowerSave | ExtendedStandby | AdcNoiseReduction) {
            self.timer2.sleep_async(m != AdcNoiseReduction);
        }
        self.power.paused = true;
        self.power.mode = Some(m);
        self.power.wake_vector = None;
        self.power.bod_off = self.bod_level_mv().is_some()
            && !matches!(m, Idle | AdcNoiseReduction)
            && self.current_tick.0 <= self.power.bod_active;
        let c = Clocks::sleeping(self.stopped_modules(), m, self.timer2.asynchronous());
        if c.live(ADC) {
            self.adc.sleep_trigger();
        }
        self.qualify_wake(m, c);
    }

    fn qualify_wake(&mut self, m: SleepMode, c: Clocks) {
        if self.power.ready.is_none()
            && let Some((vector, _)) = self.priority_irq(c)
        {
            self.power.wake_vector = Some(vector);
            let start = match m {
                PowerDown | PowerSave => self.power.clock.wake(),
                Standby | ExtendedStandby => 6,
                _ => 0,
            };
            self.power.ready = Some(
                self.current_tick.0
                    + start
                    + 4
                    + if self.power.bod_off {
                        (u64::from(self.sys_clk_hz()) * 60).div_ceil(1_000_000)
                    } else {
                        0
                    },
            );
        }
    }

    pub fn next_sleep_deadline(&self) -> Option<Tick> {
        let m = self.power.mode?;
        let c = Clocks::sleeping(self.stopped_modules(), m, self.timer2.asynchronous());
        let now = self.current_tick.0;
        if c.io && self.coupled() {
            return Some(Tick(now + 1));
        }
        if c.io
            && self.ac.observation_would_change(
                self.adc.acme(),
                self.adc.aden(),
                self.adc.selected_channel_mv(),
            )
        {
            return Some(Tick(now + 1));
        }
        let mut n = self
            .wdt
            .next_event_in()
            .min(self.eeprom.next_event_in())
            .min(self.flash_controller.next_event_in(now).max(1));
        if c.io {
            n = n.min(self.extint.next_flag().saturating_sub(now));
        }
        if self.timer_pins() || self.serial_pins() {
            n = n.min(self.pin_deadline(c));
        }
        if c.live(TIMER0) {
            n = n.min(self.timer0.next_irq_event_in());
        }
        if c.live(TIMER1) {
            n = n.min(self.timer1.next_irq_event_in());
        }
        if c.live(TIMER2) {
            n = n.min(self.timer2.next_irq_event_in());
        }
        if c.live(ADC) {
            n = n.min(self.adc.next_event_in());
        }
        if c.live(USART) {
            n = n.min(self.usart0.next_irq_event_in());
        }
        if c.live(SPI) {
            n = n.min(self.spi.next_event_in());
        }
        if c.live(TWI) && (c.io || self.twi.external_transfer()) {
            n = n.min(self.twi.next_event_in());
        }
        let due = now
            .saturating_add(n.max(1))
            .min(self.power.ready.unwrap_or(u64::MAX));
        (due != u64::MAX).then_some(Tick(due))
    }

    #[cold]
    pub(super) fn advance_sleep_to(&mut self, limit: u64) {
        if self.reset_remaining() != 0 || self.power.supply.is_low() {
            self.advance_reset(limit);
            return;
        }
        let m = self.power.mode.unwrap();
        let c = Clocks::sleeping(self.stopped_modules(), m, self.timer2.asynchronous());
        loop {
            self.gpio.portc.connect(self.twi.pins());
            self.extint
                .sample(self.gpio.read_pins(), c.io, self.current_tick.0);
            if self.wdt.take_pending_reset() {
                self.wdt_system_reset();
                return;
            }
            self.qualify_wake(m, c);
            if self.power.ready == Some(self.current_tick.0) {
                self.power.ready = None;
                self.power.paused = false;
                self.power.mode = None;
                if std::mem::take(&mut self.power.bod_off) {
                    self.check_supply();
                    if self.power.supply.is_low() {
                        return;
                    }
                }
                self.timer2.resume_async();
                let start = self.current_tick.0;
                self.check_interrupts();
                self.advance_peripherals(self.current_tick.0 - start);
                if self.wdt.take_pending_reset() {
                    self.wdt_system_reset();
                }
                return;
            }
            if self.current_tick.0 >= limit {
                return;
            }
            let next = self.next_sleep_deadline().map_or(limit, |t| limit.min(t.0));
            let n = next - self.current_tick.0;
            self.current_tick = Tick(next);
            self.advance_gated(n, c);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_bod_and_resume() {
        let mut s = Atmega328pSystem::new();
        s.power.write_bod(0x60, 1);
        s.power.write_bod(0x40, 6);
        assert_eq!(s.power.bod_active, 0);
        s.power.write_bod(0x60, 7);
        s.power.write_bod(0x40, 11);
        for now in 11..=14 {
            s.current_tick = Tick(now);
            assert_eq!(s.mcucr() & 64 != 0, now < 14);
        }
        s.power.mode = Some(SleepMode::PowerDown);
        for ready in [None, Some(17000)] {
            s.power.ready = ready;
            let copy = s.fork().unwrap();
            assert_eq!(copy.sleep_mode(), s.sleep_mode());
            assert_eq!(copy.power.ready, ready);
        }
    }
}
