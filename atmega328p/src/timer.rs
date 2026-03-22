//! ATmega328P Timer/Counter0 (8-bit) and Timer/Counter1 (16-bit).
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

/// Clock select (CS bits) → prescaler divisor.
/// Returns 0 for "stopped" (CS=0) and the divisor for CS=1..5.
fn prescaler_divisor(cs: u8) -> u32 {
    match cs & 0x07 {
        0 => 0, // stopped
        1 => 1,
        2 => 8,
        3 => 64,
        4 => 256,
        5 => 1024,
        // 6, 7 = external clock (not emulated)
        _ => 0,
    }
}

// TIFR bit positions (shared between Timer0 and Timer1)
const TOV: u8 = 0; // Timer Overflow Flag
const OCFA: u8 = 1; // Output Compare A Match Flag
const OCFB: u8 = 2; // Output Compare B Match Flag

// TIMSK bit positions
const TOIE: u8 = 0; // Timer Overflow Interrupt Enable
const OCIEA: u8 = 1; // Output Compare A Match Interrupt Enable
const OCIEB: u8 = 2; // Output Compare B Match Interrupt Enable

/// 8-bit Timer/Counter (Timer0 or Timer2).
#[derive(Debug, Clone, Default)]
pub struct Timer8 {
    /// TCCR0A: WGM bits [1:0] + COM bits
    pub tccra: u8,
    /// TCCR0B: WGM bit [2] + CS bits [2:0]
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
    /// Prescaler counter (counts system clocks until next timer tick)
    prescaler_count: u32,
}

impl Timer8 {
    pub fn new() -> Self {
        Self::default()
    }

    /// Advance the timer by one system clock cycle.
    /// Returns true if the timer ticked (counter incremented).
    pub fn tick(&mut self) -> bool {
        let cs = self.tccrb & 0x07;
        let divisor = prescaler_divisor(cs);
        if divisor == 0 {
            return false; // timer stopped
        }

        self.prescaler_count += 1;
        if self.prescaler_count < divisor {
            return false;
        }
        self.prescaler_count = 0;

        let wgm = (self.tccra & 0x03) | ((self.tccrb >> 1) & 0x04);

        match wgm {
            // Normal mode (WGM = 0): count 0→255, overflow at 0xFF→0x00
            0 => {
                if self.tcnt == 0xFF {
                    self.tcnt = 0;
                    self.tifr |= 1 << TOV;
                } else {
                    self.tcnt = self.tcnt.wrapping_add(1);
                }
                // Compare match checks
                if self.tcnt == self.ocra {
                    self.tifr |= 1 << OCFA;
                }
                if self.tcnt == self.ocrb {
                    self.tifr |= 1 << OCFB;
                }
            }
            // CTC mode (WGM = 2): count up, clear to 0 on match with OCRA.
            // No overflow flag — CTC wrap is not an overflow event.
            2 => {
                if self.tcnt >= self.ocra {
                    // Match: set flag and reset counter
                    self.tifr |= 1 << OCFA;
                    self.tcnt = 0;
                } else {
                    self.tcnt = self.tcnt.wrapping_add(1);
                    // Check match after increment (handles OCR0A > 0)
                    if self.tcnt == self.ocra {
                        self.tifr |= 1 << OCFA;
                    }
                }
                if self.tcnt == self.ocrb {
                    self.tifr |= 1 << OCFB;
                }
            }
            // Other WGM modes (Fast PWM, Phase Correct): simplified as Normal
            _ => {
                if self.tcnt == 0xFF {
                    self.tcnt = 0;
                    self.tifr |= 1 << TOV;
                } else {
                    self.tcnt = self.tcnt.wrapping_add(1);
                }
                if self.tcnt == self.ocra {
                    self.tifr |= 1 << OCFA;
                }
                if self.tcnt == self.ocrb {
                    self.tifr |= 1 << OCFB;
                }
            }
        }

        true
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
            TimerIrq::Overflow => self.tifr &= !(1 << TOV),
        }
    }

    /// Handle I/O register read (for Timer0: data addr 0x44-0x48, 0x35, 0x6E).
    pub fn io_read(&self, base: TimerBase, addr: u32) -> Option<u8> {
        match (base, addr) {
            (TimerBase::Timer0, 0x44) => Some(self.tccra),
            (TimerBase::Timer0, 0x45) => Some(self.tccrb),
            (TimerBase::Timer0, 0x46) => Some(self.tcnt),
            (TimerBase::Timer0, 0x47) => Some(self.ocra),
            (TimerBase::Timer0, 0x48) => Some(self.ocrb),
            (TimerBase::Timer0, 0x35) => Some(self.tifr),
            (TimerBase::Timer0, 0x6E) => Some(self.timsk),
            _ => None,
        }
    }

    /// Handle I/O register write. Returns true if handled.
    pub fn io_write(&mut self, base: TimerBase, addr: u32, value: u8) -> bool {
        match (base, addr) {
            (TimerBase::Timer0, 0x44) => {
                self.tccra = value;
                true
            }
            (TimerBase::Timer0, 0x45) => {
                self.tccrb = value;
                true
            }
            (TimerBase::Timer0, 0x46) => {
                self.tcnt = value;
                true
            }
            (TimerBase::Timer0, 0x47) => {
                self.ocra = value;
                true
            }
            (TimerBase::Timer0, 0x48) => {
                self.ocrb = value;
                true
            }
            (TimerBase::Timer0, 0x35) => {
                // TIFR: write-1-to-clear
                self.tifr &= !value;
                true
            }
            (TimerBase::Timer0, 0x6E) => {
                self.timsk = value;
                true
            }
            _ => false,
        }
    }
}

/// Which timer base these registers belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerBase {
    Timer0,
    Timer1,
}

/// Timer interrupt type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerIrq {
    Overflow,
    CompareA,
    CompareB,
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
        TimerIrq::Overflow => TIMER0_OVF_VECT,
    }
}

#[cfg(test)]
mod tests {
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
        assert!(t.tifr & (1 << OCFA) != 0);

        t.tick(); // should clear to 0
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

        t.tick(); // tcnt = 2 → match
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
}
