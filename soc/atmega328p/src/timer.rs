//! ATmega328P Timer/Counter0 (8-bit), Timer/Counter1 (16-bit), Timer/Counter2 (8-bit).
//!
//! Timer0 registers (data addresses):
//!   TCCR0A=0x44, TCCR0B=0x45, TCNT0=0x46, OCR0A=0x47, OCR0B=0x48
//!   TIMSK0=0x6E, TIFR0=0x35
//!
//! Timer1 registers (data addresses):
//!   TCCR1A=0x80, TCCR1B=0x81, TCCR1C=0x82
//!   TCNT1L=0x84, TCNT1H=0x85, OCR1AL=0x88, OCR1AH=0x89
//!   OCR1BL=0x8A, OCR1BH=0x8B, ICR1L=0x86, ICR1H=0x87
//!   TIMSK1=0x6F, TIFR1=0x36
//!
//! Timer2 registers (data addresses):
//!   TCCR2A=0xB0, TCCR2B=0xB1, TCNT2=0xB2, OCR2A=0xB3, OCR2B=0xB4
//!   TIMSK2=0x70, TIFR2=0x37

mod asynchronous;
mod wave;
use wave::{Mode, Wave};

/// Prescaler table for Timer0 and Timer1: CS → divisor.
/// Index by CS bits (0..7). 0 = stopped, 6/7 = external clock.
const PRESCALER_01: [u32; 8] = [0, 1, 8, 64, 256, 1024, 0, 0];

/// Prescaler table for Timer2 (different divisors from Timer0/1).
/// CS → divisor: 0=stop, 1=1, 2=8, 3=32, 4=64, 5=128, 6=256, 7=1024.
const PRESCALER_2: [u32; 8] = [0, 1, 8, 32, 64, 128, 256, 1024];

// TIFR bit positions (shared between Timer0 and Timer1)
const TOV: u8 = 0; // Timer Overflow Flag
const OCFA: u8 = 1; // Output Compare A Match Flag
const OCFB: u8 = 2; // Output Compare B Match Flag

// TIMSK bit positions
const TOIE: u8 = 0; // Timer Overflow Interrupt Enable
const OCIEA: u8 = 1; // Output Compare A Match Interrupt Enable
const OCIEB: u8 = 2; // Output Compare B Match Interrupt Enable

/// 8-bit Timer/Counter (Timer0 or Timer2).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Timer8 {
    pub(crate) osc_erratum: bool,
    pub(crate) warned_osc: bool,
    tosc: Option<Box<asynchronous::Tosc>>,
    gtccr: u8,
    /// TCCR0A: WGM bits `[1:0]` + COM bits
    pub tccra: u8,
    /// TCCR0B: WGM bit `[2]` + CS bits `[2:0]`
    pub tccrb: u8,
    /// Counter value
    pub tcnt: u8,
    /// Output compare A
    pub ocra: u8,
    /// Output compare B
    pub ocrb: u8,
    /// Interrupt mask (TOIE, OCIEA, OCIEB)
    pub timsk: u8,
    /// Interrupt flags (TOV, OCFA, OCFB)
    pub tifr: u8,
    /// Free-running phase. Each prescaler tap uses only its low bits.
    pub(crate) prescaler_count: u32,
    pub(crate) wave: Wave,
    /// Prescaler lookup table (Timer0/1 and Timer2 have different divisors).
    #[serde(skip, default = "default_prescaler_table")]
    prescaler_table: &'static [u32; 8],
}

fn default_prescaler_table() -> &'static [u32; 8] {
    &PRESCALER_01
}

impl Timer8 {
    pub(crate) fn restore_registers_from(&mut self, saved: Self) {
        *self = Self {
            prescaler_table: self.prescaler_table,
            ..saved
        };
    }
}

impl Default for Timer8 {
    fn default() -> Self {
        Self::new()
    }
}

impl Timer8 {
    pub fn reset(&mut self) {
        let tosc = self.tosc.take().map(|mut t| {
            t.reset();
            t
        });
        *self = Self {
            prescaler_table: self.prescaler_table,
            tosc,
            osc_erratum: self.osc_erratum,
            warned_osc: self.warned_osc,
            ..Self::new()
        };
    }

    fn mode(&self) -> Mode {
        Mode([0, 1, 4, 5, 13, 11, 13, 15][((self.tccra & 3) | ((self.tccrb >> 1) & 4)) as usize])
    }
    fn ocr(&self) -> [u16; 2] {
        [self.ocra as u16, self.ocrb as u16]
    }
    pub(crate) fn pins(&self) -> (u8, u8) {
        (self.mode().connected(self.tccra), self.wave.output)
    }
    pub fn next_irq_event_in(&self) -> u64 {
        self.deadline(self.timsk & !self.tifr & 7)
    }
    pub(crate) fn next_pin_event(&self) -> u64 {
        self.deadline(39)
    }
    fn deadline(&self, needed: u8) -> u64 {
        if needed == 0 {
            return u64::MAX;
        }
        if self.asynchronous() {
            return self.tosc.as_ref().unwrap().next();
        }
        let div = self.prescaler_table[(self.tccrb & 7) as usize];
        if div == 0 || self.gtccr & 2 != 0 || self.wave.held {
            return u64::MAX;
        }
        let edges = self.wave.distance(
            self.mode(),
            u8::MAX as u16,
            self.tcnt as u16,
            self.ocr(),
            0,
            needed,
        );
        if edges == u64::MAX {
            return edges;
        }
        edges * div as u64 - (self.prescaler_count & (div - 1)) as u64
    }
    /// Create a new Timer8 with Timer0/1 prescaler table.
    pub fn new() -> Self {
        Self {
            tccra: 0,
            tccrb: 0,
            tcnt: 0,
            ocra: 0,
            ocrb: 0,
            timsk: 0,
            tifr: 0,
            prescaler_count: 0,
            wave: Wave::default(),
            tosc: None,
            osc_erratum: false,
            warned_osc: false,
            gtccr: 0,
            prescaler_table: &PRESCALER_01,
        }
    }

    /// Create a new Timer8 with Timer2 prescaler table (1,8,32,64,128,256,1024).
    pub fn new_timer2() -> Self {
        Self {
            prescaler_table: &PRESCALER_2,
            ..Self::new()
        }
    }

    pub(crate) fn held(&self) -> bool {
        self.gtccr & 2 != 0
    }
    pub fn tick(&mut self) -> bool {
        self.advance(1)
    }
    #[inline(always)]
    pub fn advance(&mut self, n: u64) -> bool {
        if self.asynchronous() {
            return self.advance_async(n);
        }
        if self.gtccr & 2 != 0 || self.wave.held {
            return false;
        }
        let div = self.prescaler_table[(self.tccrb & 7) as usize];
        let phase = self.prescaler_count;
        self.prescaler_count = phase.wrapping_add(n as u32);
        if div == 0 {
            return false;
        }
        let edges = (n + u64::from(phase & (div - 1))) >> div.trailing_zeros();
        if edges == 0 {
            return false;
        }
        self.count(edges);
        true
    }
    pub(crate) fn external(&mut self, level: bool) {
        if self.wave.sample(level, self.tccrb & 7) {
            self.count(1);
        }
    }
    fn count(&mut self, n: u64) {
        // Most interrupt-only CTC spans fit before the second clear.
        if self.tccra == 2
            && self.tccrb & 8 == 0
            && !self.wave.inhibit
            && self.tcnt <= self.ocra
            && self.ocra != u8::MAX
        {
            let end = u64::from(self.tcnt) + n;
            let period = u64::from(self.ocra) + 1;
            if end < 2 * period {
                if self.ocrb <= self.ocra
                    && end > u64::from(self.ocrb) + if self.ocrb < self.tcnt { period } else { 0 }
                {
                    self.tifr |= 4;
                }
                self.tcnt = if end >= period {
                    self.tifr |= 2;
                    (end - period) as u8
                } else {
                    end as u8
                };
                return;
            }
        }
        self.tcnt = self.wave.advance(
            self.mode(),
            u8::MAX as u16,
            self.tcnt as u16,
            self.ocr(),
            0,
            self.tccra,
            &mut self.tifr,
            n,
        ) as u8;
    }
    /// Check if any enabled interrupt is pending.
    pub fn pending_irq(&self) -> Option<TimerIrq> {
        // Priority: Compare A > Compare B > Overflow
        if self.timsk & (1 << OCIEA) != 0 && self.tifr & (1 << OCFA) != 0 {
            return Some(TimerIrq::CompareA);
        }
        if self.timsk & (1 << OCIEB) != 0 && self.tifr & (1 << OCFB) != 0 {
            return Some(TimerIrq::CompareB);
        }
        if self.timsk & (1 << TOIE) != 0 && self.tifr & (1 << TOV) != 0 {
            return Some(TimerIrq::Overflow);
        }
        None
    }

    /// Clear the interrupt flag for a given IRQ (called on interrupt entry).
    pub fn clear_irq(&mut self, irq: TimerIrq) {
        match irq {
            TimerIrq::CompareA => self.tifr &= !(1 << OCFA),
            TimerIrq::CompareB => self.tifr &= !(1 << OCFB),
            TimerIrq::Capture => self.tifr &= !32,
            TimerIrq::Overflow => self.tifr &= !(1 << TOV),
        }
    }

    /// Handle I/O register read.
    /// Timer0: 0x44-0x48, 0x35, 0x6E. Timer2: 0xB0-0xB4, 0x37, 0x70.
    pub fn io_read(&self, base: TimerBase, addr: u32) -> Option<u8> {
        if matches!(base, TimerBase::Timer2) {
            if addr == 0x43 {
                return Some(self.gtccr);
            }
            if let Some(v) = self.async_read(addr) {
                return Some(v);
            }
            if addr == 0xb6 {
                return Some(0);
            }
        }
        match (base, addr) {
            (TimerBase::Timer0, 0x44) | (TimerBase::Timer2, 0xB0) => Some(self.tccra),
            (TimerBase::Timer0, 0x45) | (TimerBase::Timer2, 0xB1) => Some(self.tccrb),
            (TimerBase::Timer0, 0x46) | (TimerBase::Timer2, 0xB2) => Some(self.tcnt),
            (TimerBase::Timer0, 0x47) | (TimerBase::Timer2, 0xB3) => Some(self.ocra),
            (TimerBase::Timer0, 0x48) | (TimerBase::Timer2, 0xB4) => Some(self.ocrb),
            (TimerBase::Timer0, 0x35) | (TimerBase::Timer2, 0x37) => Some(self.tifr),
            (TimerBase::Timer0, 0x6E) | (TimerBase::Timer2, 0x70) => Some(self.timsk),
            _ => None,
        }
    }

    /// Handle I/O register write. Returns true if handled.
    pub fn io_write(&mut self, base: TimerBase, addr: u32, value: u8) -> bool {
        if matches!(base, TimerBase::Timer2) && self.async_write(addr, value) {
            return true;
        }
        match (base, addr) {
            (TimerBase::Timer0, 0x44) | (TimerBase::Timer2, 0xB0) => {
                self.tccra = value & 0xf3;
                self.wave.configure(self.mode(), self.tccra, 0);
                true
            }
            (TimerBase::Timer0, 0x45) | (TimerBase::Timer2, 0xB1) => {
                self.tccrb = value & 15;
                self.wave.configure(self.mode(), self.tccra, value);
                true
            }
            (TimerBase::Timer0, 0x46) | (TimerBase::Timer2, 0xB2) => {
                self.wave.inhibit = true;
                self.tcnt = value;
                true
            }
            (TimerBase::Timer0, 0x47) | (TimerBase::Timer2, 0xB3) => {
                self.wave.buffer(self.mode(), self.ocr());
                self.ocra = value;
                true
            }
            (TimerBase::Timer0, 0x48) | (TimerBase::Timer2, 0xB4) => {
                self.wave.buffer(self.mode(), self.ocr());
                self.ocrb = value;
                true
            }
            (TimerBase::Timer0, 0x35) | (TimerBase::Timer2, 0x37) => {
                // TIFR: write-1-to-clear
                self.tifr &= !value;
                true
            }
            (TimerBase::Timer0, 0x6E) | (TimerBase::Timer2, 0x70) => {
                self.timsk = value & 7;
                true
            }
            _ => false,
        }
    }
}

/// Which timer base these registers belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TimerBase {
    Timer0,
    Timer1,
    Timer2,
}

/// Timer interrupt type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TimerIrq {
    Overflow,
    CompareA,
    CompareB,
    Capture,
}

/// ATmega328P Timer0 interrupt vector numbers.
/// Each vector occupies 2 words. interrupt::enter_interrupt computes
/// PC = vector_num * 2 (word address).
pub const TIMER0_COMPA_VECT: u32 = 14; // PC = 0x1C (word), byte addr 0x38
pub const TIMER0_COMPB_VECT: u32 = 15; // PC = 0x1E (word), byte addr 0x3C
pub const TIMER0_OVF_VECT: u32 = 16; // PC = 0x20 (word), byte addr 0x40

/// Map Timer0 IRQ to vector number.
pub fn timer0_vector(irq: TimerIrq) -> u32 {
    match irq {
        TimerIrq::CompareA => TIMER0_COMPA_VECT,
        TimerIrq::CompareB => TIMER0_COMPB_VECT,
        TimerIrq::Capture => unreachable!(),
        TimerIrq::Overflow => TIMER0_OVF_VECT,
    }
}

/// ATmega328P Timer1 interrupt vector numbers.
pub const TIMER1_COMPA_VECT: u32 = 11; // PC = 0x16 (word), byte addr 0x2C
pub const TIMER1_COMPB_VECT: u32 = 12; // PC = 0x18 (word), byte addr 0x30
pub const TIMER1_OVF_VECT: u32 = 13; // PC = 0x1A (word), byte addr 0x34

/// Map Timer1 IRQ to vector number.
pub fn timer1_vector(irq: TimerIrq) -> u32 {
    match irq {
        TimerIrq::CompareA => TIMER1_COMPA_VECT,
        TimerIrq::CompareB => TIMER1_COMPB_VECT,
        TimerIrq::Capture => 10,
        TimerIrq::Overflow => TIMER1_OVF_VECT,
    }
}

/// ATmega328P Timer2 interrupt vector numbers.
pub const TIMER2_COMPA_VECT: u32 = 7; // PC = 0x0E (word), byte addr 0x1C
pub const TIMER2_COMPB_VECT: u32 = 8; // PC = 0x10 (word), byte addr 0x20
pub const TIMER2_OVF_VECT: u32 = 9; // PC = 0x12 (word), byte addr 0x24

/// Map Timer2 IRQ to vector number.
pub fn timer2_vector(irq: TimerIrq) -> u32 {
    match irq {
        TimerIrq::CompareA => TIMER2_COMPA_VECT,
        TimerIrq::CompareB => TIMER2_COMPB_VECT,
        TimerIrq::Capture => unreachable!(),
        TimerIrq::Overflow => TIMER2_OVF_VECT,
    }
}

// === Timer1 (16-bit) ===

/// The input of the capture unit: a noise canceler and the edge detector of T1 (section 16.6).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Capture {
    /// Output of the noise canceler, which follows the pin while it is off.
    filtered: bool,
    /// Successive samples that differ from `filtered`.
    count: u8,
    samples: u8,
}

impl Capture {
    /// Every step asks this, so it is one comparison.
    #[inline(always)]
    fn settled(&self, level: bool) -> bool {
        let state = u32::from_le_bytes([u8::from(self.filtered), self.count, self.samples & 7, 0]);
        state == u32::from(level) * 0x07_00_01
    }
    /// Take the sample of one clock. Returns the level after an edge.
    fn sample(&mut self, level: bool, cancel_noise: bool) -> Option<bool> {
        let input = if cancel_noise { self.filtered } else { level };
        self.samples = (self.samples << 1 | u8::from(input)) & 15;
        self.count = if self.filtered == level {
            0
        } else {
            self.count + 1
        };
        if !cancel_noise || self.count == 4 {
            self.filtered = level;
            self.count = 0;
        }
        match self.samples >> 2 {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }
}

/// 16-bit Timer/Counter1.
///
/// AVR 16-bit timer registers use a shared TEMP register for atomic access:
/// - Write: high byte is buffered in `temp`, committed when low byte is written
/// - Read: reading the low byte latches the high byte into `temp`
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Timer16 {
    pub tccra: u8,
    pub tccrb: u8,
    pub tccrc: u8,
    pub tcnt: u16,
    pub ocra: u16,
    pub ocrb: u16,
    pub icr: u16,
    capture: Capture,
    pub timsk: u8,
    pub tifr: u8,
    pub(crate) prescaler_count: u32,
    pub(crate) wave: Wave,
    /// Shared TEMP register for 16-bit atomic access.
    temp: u8,
}

impl Timer16 {
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    fn mode(&self) -> Mode {
        Mode((self.tccra & 3) | ((self.tccrb >> 1) & 12))
    }
    fn ocr(&self) -> [u16; 2] {
        [self.ocra, self.ocrb]
    }
    pub(crate) fn pins(&self) -> (u8, u8) {
        (self.mode().connected(self.tccra), self.wave.output)
    }
    pub fn next_irq_event_in(&self) -> u64 {
        self.deadline(self.timsk & !self.tifr & 39)
    }
    pub(crate) fn next_pin_event(&self) -> u64 {
        self.deadline(39)
    }
    fn deadline(&self, needed: u8) -> u64 {
        if needed == 0 {
            return u64::MAX;
        }

        let div = PRESCALER_01[(self.tccrb & 7) as usize];
        if div == 0 || self.wave.held {
            return u64::MAX;
        }
        let edges = self.wave.distance(
            self.mode(),
            u16::MAX,
            self.tcnt,
            self.ocr(),
            self.icr,
            needed,
        );
        if edges == u64::MAX {
            return edges;
        }
        edges * div as u64 - (self.prescaler_count & (div - 1)) as u64
    }
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tick(&mut self) -> bool {
        self.advance(1)
    }
    #[inline(always)]
    pub fn advance(&mut self, n: u64) -> bool {
        if self.wave.held {
            return false;
        }
        let div = PRESCALER_01[(self.tccrb & 7) as usize];
        let phase = self.prescaler_count;
        self.prescaler_count = phase.wrapping_add(n as u32);
        if div == 0 {
            return false;
        }
        let edges = (n + u64::from(phase & (div - 1))) >> div.trailing_zeros();
        if edges == 0 {
            return false;
        }
        self.count(edges);
        true
    }
    pub(crate) fn external(&mut self, level: bool) {
        if self.wave.sample(level, self.tccrb & 7) {
            self.count(1);
        }
    }
    fn count(&mut self, n: u64) {
        // Most interrupt-only CTC spans fit before the second clear.
        if self.tccra == 0
            && self.tccrb & 24 == 8
            && !self.wave.inhibit
            && self.tcnt <= self.ocra
            && self.ocra != u16::MAX
        {
            let end = u64::from(self.tcnt) + n;
            let period = u64::from(self.ocra) + 1;
            if end < 2 * period {
                if self.ocrb <= self.ocra
                    && end > u64::from(self.ocrb) + if self.ocrb < self.tcnt { period } else { 0 }
                {
                    self.tifr |= 4;
                }
                self.tcnt = if end >= period {
                    self.tifr |= 2;
                    (end - period) as u16
                } else {
                    end as u16
                };
                return;
            }
        }
        self.tcnt = self.wave.advance(
            self.mode(),
            u16::MAX,
            self.tcnt,
            self.ocr(),
            self.icr,
            self.tccra,
            &mut self.tifr,
            n,
        );
    }
    /// Whether the capture unit has nothing left to do for this level.
    #[inline(always)]
    pub(crate) fn capture_settled(&self, level: bool) -> bool {
        self.capture.settled(level)
    }
    pub(crate) fn capture(&mut self, level: bool) {
        let Some(level) = self.capture.sample(level, self.tccrb & 128 != 0) else {
            return;
        };
        let mode = (self.tccra & 3) | ((self.tccrb & 24) >> 1);
        if level == (self.tccrb & 64 != 0) && !matches!(mode, 8 | 10 | 12 | 14) {
            self.icr = self.tcnt;
            self.tifr |= 32;
        }
    }

    pub fn pending_irq(&self) -> Option<TimerIrq> {
        if self.timsk & self.tifr & 32 != 0 {
            return Some(TimerIrq::Capture);
        }
        if self.timsk & (1 << OCIEA) != 0 && self.tifr & (1 << OCFA) != 0 {
            return Some(TimerIrq::CompareA);
        }
        if self.timsk & (1 << OCIEB) != 0 && self.tifr & (1 << OCFB) != 0 {
            return Some(TimerIrq::CompareB);
        }
        if self.timsk & (1 << TOIE) != 0 && self.tifr & (1 << TOV) != 0 {
            return Some(TimerIrq::Overflow);
        }
        None
    }

    pub fn clear_irq(&mut self, irq: TimerIrq) {
        match irq {
            TimerIrq::CompareA => self.tifr &= !(1 << OCFA),
            TimerIrq::CompareB => self.tifr &= !(1 << OCFB),
            TimerIrq::Capture => self.tifr &= !32,
            TimerIrq::Overflow => self.tifr &= !(1 << TOV),
        }
    }

    /// Set the TEMP register directly (used by system layer for read-triggered latch).
    pub fn set_temp(&mut self, value: u8) {
        self.temp = value;
    }

    /// Read a Timer1 register without triggering TEMP latch (for system sync).
    /// TCNT1H and ICR1H return the latched TEMP value, preserving
    /// AVR atomic read semantics across instruction boundaries.
    pub fn io_read_raw(&self, addr: u32) -> Option<u8> {
        match addr {
            0x80 => Some(self.tccra),
            0x81 => Some(self.tccrb),
            0x82 => Some(self.tccrc),
            0x84 => Some(self.tcnt as u8),
            0x85 => Some(self.temp), // Latched high byte, not live
            0x86 => Some(self.icr as u8),
            0x87 => Some(self.temp), // Latched high byte, not live
            0x88 => Some(self.ocra as u8),
            0x89 => Some((self.ocra >> 8) as u8),
            0x8A => Some(self.ocrb as u8),
            0x8B => Some((self.ocrb >> 8) as u8),
            0x36 => Some(self.tifr),
            0x6F => Some(self.timsk),
            _ => None,
        }
    }

    /// Handle I/O register read (Timer1 data addresses).
    /// Reading a low byte latches the high byte into TEMP for atomic 16-bit reads.
    pub fn io_read(&mut self, addr: u32) -> Option<u8> {
        match addr {
            0x80 => Some(self.tccra),
            0x81 => Some(self.tccrb),
            0x82 => Some(self.tccrc),
            0x84 => {
                // TCNT1L: latch TCNT1H into temp
                self.temp = (self.tcnt >> 8) as u8;
                Some(self.tcnt as u8)
            }
            0x85 => Some(self.temp), // TCNT1H: return latched
            0x86 => {
                self.temp = (self.icr >> 8) as u8;
                Some(self.icr as u8)
            }
            0x87 => Some(self.temp), // ICR1H: return latched
            0x88 => Some(self.ocra as u8),
            0x89 => Some((self.ocra >> 8) as u8),
            0x8A => Some(self.ocrb as u8),
            0x8B => Some((self.ocrb >> 8) as u8),
            0x36 => Some(self.tifr),
            0x6F => Some(self.timsk),
            _ => None,
        }
    }

    /// Handle I/O register write.
    /// Writing a high byte buffers into TEMP; writing the low byte commits both atomically.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0x80 => {
                self.tccra = value & 0xf3;
                self.wave.configure(self.mode(), self.tccra, 0);
                true
            }
            0x81 => {
                self.tccrb = value & 0xdf;
                self.wave.configure(self.mode(), self.tccra, 0);
                true
            }
            0x82 => {
                self.wave.configure(self.mode(), self.tccra, value);
                true
            }
            // 16-bit write: high → temp, low commits (temp << 8 | low)
            0x84 => {
                self.wave.inhibit = true;
                self.tcnt = (self.temp as u16) << 8 | value as u16;
                true
            }
            0x85 => {
                self.temp = value;
                true
            }
            0x86 => {
                // Writable only while ICR1 is TOP (section 16.6).
                if matches!(self.mode().0, 8 | 10 | 12 | 14) {
                    self.icr = (self.temp as u16) << 8 | value as u16;
                }
                true
            }
            0x87 => {
                self.temp = value;
                true
            }
            0x88 => {
                self.wave.buffer(self.mode(), self.ocr());
                self.ocra = self.mode().mask_ocr(u16::from_be_bytes([self.temp, value]));
                true
            }
            0x89 => {
                self.temp = value;
                true
            }
            0x8A => {
                self.wave.buffer(self.mode(), self.ocr());
                self.ocrb = self.mode().mask_ocr(u16::from_be_bytes([self.temp, value]));
                true
            }
            0x8B => {
                self.temp = value;
                true
            }
            0x36 => {
                self.tifr &= !value;
                true
            }
            0x6F => {
                self.timsk = value & 0x27;
                true
            }
            _ => false,
        }
    }
}

impl mimop::state::RestoreState for Timer8 {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.tosc.as_ref().is_some_and(|t| !t.valid()) {
            return Err(mimop::state::StateError::InvalidState(
                "Timer2 clock".into(),
            ));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

impl mimop::state::RestoreState for Timer16 {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.capture.count > 3 || self.capture.samples > 15 {
            return Err(mimop::state::StateError::InvalidState(
                "Timer1 capture".into(),
            ));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]
        #[test]
        fn event_budget_precedes_first_flag_edge_and_ctc_is_exact(
            config in any::<u8>(), ctc in any::<bool>(), cs in 0u8..8, count in any::<u16>(),
            top in 0u8..32, compare_b in 0u8..40,
            mask in 0u8..8, flags in 0u8..8, phase in 0u16..1024,
        ) {
            let mut t8 = super::Timer8::new();
            t8.tccra = if ctc { config & !3 | 2 } else { config };
            t8.tccrb = if ctc { config & !0x0f | cs } else { config & !7 | cs };
            t8.tcnt = count as u8;
            t8.ocra = top;
            t8.ocrb = compare_b;
            t8.timsk = mask;
            t8.tifr = flags;
            for _ in 0..phase { t8.tick(); }
            let needed = t8.timsk & !t8.tifr & 7;
            let predicted = t8.next_irq_event_in();
            let mut actual = u64::MAX;
            for cycle in 1..=40_000u64 {
                t8.tick();
                if t8.tifr & needed != 0 { actual = cycle; break; }
            }
            prop_assert!(predicted <= actual);
            if ctc { prop_assert_eq!(predicted.min(40001), actual.min(40001)); }

            let mut t16 = super::Timer16::new();
            t16.tccra = if ctc { config & !3 } else { config };
            t16.tccrb = if ctc { (config & !0x1f) | 0x08 | cs } else { config & !7 | cs };
            t16.tcnt = count;
            t16.ocra = u16::from(top);
            t16.ocrb = u16::from(compare_b);
            t16.timsk = mask;
            t16.tifr = flags;
            for _ in 0..phase { t16.tick(); }
            let needed = t16.timsk & !t16.tifr & 7;
            let predicted = t16.next_irq_event_in();
            let mut actual = u64::MAX;
            for cycle in 1..=40_000u64 {
                t16.tick();
                if t16.tifr & needed != 0 { actual = cycle; break; }
            }
            prop_assert!(predicted <= actual);
            if ctc { prop_assert_eq!(predicted.min(40001), actual.min(40001)); }
        }
    }
    use super::*;

    #[test]
    fn timer_stopped_by_default() {
        let mut t = Timer8::default();
        assert!(!t.tick());
        assert_eq!(t.tcnt, 0);
    }

    #[test]
    fn normal_mode_overflow() {
        let mut t = Timer8 {
            tccrb: 1, // CS=1, no prescaler
            tcnt: 0xFE,
            ..Default::default()
        };

        t.tick(); // 0xFE → 0xFF
        assert_eq!(t.tcnt, 0xFF);
        assert_eq!(t.tifr & (1 << TOV), 0);

        t.tick(); // 0xFF → 0x00, overflow
        assert_eq!(t.tcnt, 0);
        assert!(t.tifr & (1 << TOV) != 0);
    }

    #[test]
    fn ctc_mode_clear_on_match() {
        let mut t = Timer8 {
            tccra: 0x02, // WGM = 2 (CTC)
            tccrb: 1,    // CS=1
            ocra: 3,     // TOP = 3
            ..Default::default()
        };

        for _ in 0..3 {
            t.tick();
        }
        assert_eq!(t.tcnt, 3);
        assert_eq!(t.tifr & 2, 0);

        t.tick(); // should clear to 0
        assert_ne!(t.tifr & 2, 0);
        assert_eq!(t.tcnt, 0);
    }

    #[test]
    fn ctc_mode_ocra_zero() {
        // OCR0A = 0: compare match fires every timer clock
        let mut t = Timer8 {
            tccra: 0x02, // WGM = 2 (CTC)
            tccrb: 1,    // CS=1
            ocra: 0,     // TOP = 0
            ..Default::default()
        };

        t.tick();
        assert!(t.tifr & (1 << OCFA) != 0, "OCFA should fire with OCR0A=0");
        assert_eq!(t.tcnt, 0, "counter should stay at 0");
    }

    #[test]
    fn prescaler_divides() {
        let mut t = Timer8 {
            tccrb: 2, // CS=2, prescaler /8
            ..Default::default()
        };

        for _ in 0..7 {
            assert!(!t.tick());
        }
        assert!(t.tick()); // 8th system clock → timer ticks
        assert_eq!(t.tcnt, 1);
    }

    #[test]
    fn compare_match_irq() {
        let mut t = Timer8 {
            tccrb: 1,
            ocra: 2,
            timsk: 1 << OCIEA,
            ..Default::default()
        };

        t.tick(); // tcnt = 1
        assert!(t.pending_irq().is_none());

        t.tick();
        assert!(t.pending_irq().is_none());
        t.tick();
        assert_eq!(t.pending_irq(), Some(TimerIrq::CompareA));

        t.clear_irq(TimerIrq::CompareA);
        assert!(t.pending_irq().is_none());
    }

    #[test]
    fn overflow_irq() {
        let mut t = Timer8 {
            tccrb: 1,
            tcnt: 0xFF,
            timsk: 1 << TOIE,
            ..Default::default()
        };

        t.tick(); // overflow
        assert_eq!(t.pending_irq(), Some(TimerIrq::Overflow));
    }

    #[test]
    fn tifr_write_1_to_clear() {
        let mut t = Timer8 {
            tifr: 0x07, // all flags set
            ..Default::default()
        };
        t.io_write(TimerBase::Timer0, 0x35, 0x01); // clear TOV only
        assert_eq!(t.tifr, 0x06);
    }

    // === Timer16 TEMP register tests ===

    #[test]
    fn timer16_write_high_low_commits_16bit() {
        let mut t = Timer16::new();
        // Write OCR1AH=0x12 (buffers in TEMP), then OCR1AL=0x34 (commits)
        t.io_write(0x89, 0x12); // OCR1AH → temp = 0x12
        t.io_write(0x88, 0x34); // OCR1AL → ocra = (0x12 << 8) | 0x34
        assert_eq!(t.ocra, 0x1234);
    }

    #[test]
    fn timer16_read_low_latches_high() {
        let mut t = Timer16::new();
        t.tcnt = 0xABCD;
        // Read TCNT1L → should latch TCNT1H (0xAB) into TEMP
        let low = t.io_read(0x84).unwrap();
        assert_eq!(low, 0xCD);
        // Read TCNT1H → should return latched 0xAB
        let high = t.io_read(0x85).unwrap();
        assert_eq!(high, 0xAB);
    }

    #[test]
    fn timer16_icr_read_latches_separately() {
        let mut t = Timer16::new();
        t.tcnt = 0x1234;
        t.icr = 0x5678;
        // Read ICR1L → should latch ICR1H (0x56) into TEMP
        let low = t.io_read(0x86).unwrap();
        assert_eq!(low, 0x78);
        // Read ICR1H → should return latched 0x56 (not TCNT1H 0x12)
        let high = t.io_read(0x87).unwrap();
        assert_eq!(high, 0x56);
    }

    #[test]
    fn timer16_temp_shared_between_read_and_write() {
        let mut t = Timer16::new();
        // Write OCR1AH=0xAA → temp = 0xAA
        t.io_write(0x89, 0xAA);
        assert_eq!(t.temp, 0xAA);
        // Read TCNT1L → latches TCNT1H into temp, clobbering the write buffer
        t.tcnt = 0xFF00;
        t.io_read(0x84);
        assert_eq!(t.temp, 0xFF); // temp now holds TCNT1H, not 0xAA
    }

    #[test]
    fn timer16_normal_mode_overflow() {
        let mut t = Timer16 {
            tccrb: 1, // CS=1
            tcnt: 0xFFFE,
            ..Default::default()
        };
        t.tick(); // 0xFFFE → 0xFFFF
        assert_eq!(t.tcnt, 0xFFFF);
        assert_eq!(t.tifr & (1 << TOV), 0);

        t.tick(); // 0xFFFF → 0x0000, overflow
        assert_eq!(t.tcnt, 0);
        assert!(t.tifr & (1 << TOV) != 0);
    }

    #[test]
    fn timer16_ctc_mode() {
        let mut t = Timer16 {
            tccra: 0x00,
            tccrb: 0x09, // WGM=4 (CTC), CS=1
            ..Default::default()
        };
        t.ocra = 3;

        for _ in 0..3 {
            t.tick();
        }
        assert_eq!(t.tcnt, 3);
        assert_eq!(t.tifr & 2, 0);

        t.tick(); // should clear to 0
        assert_ne!(t.tifr & 2, 0);
        assert_eq!(t.tcnt, 0);
    }

    // === Timer2 prescaler tests ===

    #[test]
    fn timer2_prescaler_differs_from_timer01() {
        // Timer2 CS=3 → divisor 32, Timer0 CS=3 → divisor 64
        let mut t2 = Timer8::new_timer2();
        t2.tccrb = 3; // CS=3
        // 32 ticks for first increment
        for _ in 0..31 {
            assert!(!t2.tick());
        }
        assert!(t2.tick()); // 32nd tick → timer fires
        assert_eq!(t2.tcnt, 1);

        let mut t0 = Timer8::new();
        t0.tccrb = 3; // CS=3
        for _ in 0..31 {
            assert!(!t0.tick());
        }
        assert!(!t0.tick()); // 32nd tick → NOT yet for Timer0 (needs 64)
    }

    #[test]
    fn timer2_cs5_is_128() {
        let mut t = Timer8::new_timer2();
        t.tccrb = 5; // CS=5 → 128 for Timer2
        for _ in 0..127 {
            assert!(!t.tick());
        }
        assert!(t.tick()); // 128th tick
        assert_eq!(t.tcnt, 1);
    }

    #[test]
    fn timer2_cs7_is_1024() {
        // Timer2 CS=7 → 1024 (Timer0/1 CS=7 → 0/stopped)
        let mut t2 = Timer8::new_timer2();
        t2.tccrb = 7;
        for _ in 0..1023 {
            assert!(!t2.tick());
        }
        assert!(t2.tick());
        assert_eq!(t2.tcnt, 1);
    }

    #[test]
    fn timer2_io_read_write() {
        let mut t = Timer8::new_timer2();
        t.io_write(TimerBase::Timer2, 0xB0, 0x02); // TCCR2A
        assert_eq!(t.io_read(TimerBase::Timer2, 0xB0), Some(0x02));
        t.io_write(TimerBase::Timer2, 0xB3, 42); // OCR2A
        assert_eq!(t.io_read(TimerBase::Timer2, 0xB3), Some(42));
        t.io_write(TimerBase::Timer2, 0x37, 0x07); // TIFR2 W1C
        assert_eq!(t.tifr, 0); // all cleared
    }

    #[test]
    fn timer2_ctc_mode() {
        let mut t = Timer8::new_timer2();
        t.io_write(TimerBase::Timer2, 0xB0, 0x02); // WGM=2 (CTC)
        t.io_write(TimerBase::Timer2, 0xB1, 0x01); // CS=1
        t.io_write(TimerBase::Timer2, 0xB3, 3); // OCR2A = 3

        for _ in 0..3 {
            t.tick();
        }
        assert_eq!(t.tcnt, 3);
        assert_eq!(t.tifr & 2, 0);

        t.tick(); // should clear to 0
        assert_ne!(t.tifr & 2, 0);
        assert_eq!(t.tcnt, 0);
    }
}
