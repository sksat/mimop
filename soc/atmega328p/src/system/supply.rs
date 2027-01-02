//! The supply voltage: power-on reset and brown-out detection (sections 11.3 and 11.5).
use super::*;
use crate::reset::AvrResetCause;

/// Supply of the Arduino boards, in millivolts.
pub(crate) const VCC_MV: u32 = 5000;
/// Typical thresholds of the power-on reset and hysteresis of the detector (table 29-11).
const POWER_ON_RISING_MV: u32 = 1400;
const POWER_ON_FALLING_MV: u32 = 1300;
const HYSTERESIS_MV: u32 = 50;

/// What keeps the chip in reset while the supply is low.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Low {
    BrownOut,
    PowerOn,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Supply {
    mv: u32,
    low: Option<Low>,
}

impl Default for Supply {
    fn default() -> Self {
        Self {
            mv: VCC_MV,
            low: None,
        }
    }
}

impl Supply {
    pub(crate) fn mv(&self) -> u32 {
        self.mv
    }
    pub(crate) fn is_low(&self) -> bool {
        self.low.is_some()
    }
}

impl Atmega328pSystem {
    /// VCC and AVCC in millivolts.
    pub fn supply_mv(&self) -> u32 {
        self.power.supply.mv()
    }

    /// Set VCC and AVCC.
    pub fn set_supply_mv(&mut self, mv: u32) {
        self.power.supply.mv = mv;
        self.adc.set_avcc_mv(mv);
        // Figures 29-1 to 29-4: 4 MHz at 1.8 V, 10 MHz at 2.7 V and 20 MHz at 4.5 V.
        let limit = match mv {
            ..1800 => 0,
            1800..2700 => 4_000_000 + (mv - 1800) * 6_667,
            2700..4500 => 10_000_000 + (mv - 2700) * 5_556,
            _ => 20_000_000,
        };
        self.check_supply();
        if !self.power.supply.is_low() && self.sys_clk_hz() > limit {
            eprintln!(
                "warning: {} MHz needs more than {:.2} V. A real chip may fail",
                f64::from(self.sys_clk_hz()) / 1e6,
                f64::from(mv) / 1000.0
            );
        }
    }

    /// Enter or leave the reset that a low supply causes.
    pub(crate) fn check_supply(&mut self) {
        let Supply { mv, low } = self.power.supply;
        let detector = self.bod_level_mv().map(u32::from);
        // The thresholds are half the hysteresis below and above the level.
        let below = |low: bool| {
            let half = if low { HYSTERESIS_MV / 2 } else { 0 };
            detector.is_some_and(|level| mv < level - HYSTERESIS_MV / 2 + 2 * half)
        };
        let next = match low {
            _ if mv < POWER_ON_FALLING_MV => Some(Low::PowerOn),
            Some(Low::PowerOn) if mv <= POWER_ON_RISING_MV || below(true) => Some(Low::PowerOn),
            Some(Low::BrownOut) if below(true) => Some(Low::BrownOut),
            None if !self.power.bod_off && below(false) => Some(Low::BrownOut),
            _ => None,
        };
        if next == low {
            return;
        }
        self.power.supply.low = next;
        match next.or(low) {
            Some(Low::PowerOn) => {
                // The registers and the SRAM lose their contents.
                self.cpu = AvrCpuState::new();
                self.bus = Atmega328pBus::new();
                self.wdt.clear_mcusr();
                self.reset_with_cause(AvrResetCause::PowerOn);
            }
            // The time-out starts when the supply is back.
            _ => self.reset_with_cause(AvrResetCause::BrownOut),
        }
    }
}
