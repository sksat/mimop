//! Explicitly reported RP2350 model deviations.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Leniency {
    RomLookupIgnoresSecurity,
    UartFallbackClock,
    HostDrainBypassedWire,
    ResetsAccessUngated,
    PllInstantLock,
    TimerWithoutTick,
    FixedSysClock,
    TickRateFixed,
    PsmNotModelled,
    AdcFixedClock,
    CoreSightDreq,
    AccessctrlEnforcement,
    SauAccessEnforcement,
    XipCacheUnmodelled,
    DeterministicTrng,
    DeepSleepAsSleep,
    DebugPins,
    BusTiming,
    ClockGate,
    UsbPhy,
    FirmwareTrace,
    AuxCtrl,
}

impl Leniency {
    pub fn description(self) -> &'static str {
        match self {
            Self::RomLookupIgnoresSecurity => {
                "Secure image runs without TrustZone: TT reports Non-secure, so ROM lookups use NONSEC flags and resolve Secure-only entries"
            }
            Self::UartFallbackClock => "UART uses 48 MHz fallback while clk_peri is unavailable",
            Self::HostDrainBypassedWire => {
                "host drain returned pending UART bytes without wire timing"
            }
            Self::ResetsAccessUngated => "RESETS gating is incomplete",
            Self::PllInstantLock => "PLL locks immediately after valid programming and power-up",
            Self::TimerWithoutTick => {
                "TIMER and SysTick advance without configured TICKS generators"
            }
            Self::FixedSysClock => "CPU and timers use fixed 150 MHz clk_sys",
            Self::TickRateFixed => {
                "TIMER0/1, SysTick and WATCHDOG ticks assume 1 µs where clk_ref or TICKS CYCLES give another rate"
            }
            Self::PsmNotModelled => {
                "Power sequencing is instantaneous. Rail voltages, thresholds and oscillator trim are unmodelled"
            }
            Self::AdcFixedClock => {
                "ADC converts at 48 MHz clk_adc timing regardless of CLOCKS configuration"
            }
            Self::CoreSightDreq => {
                "DREQ 53 waits for externally supplied TPIU samples. Internal trace generation is unsupported"
            }
            Self::AccessctrlEnforcement => {
                "ACCESSCTRL enforcement is incomplete on Arm and DMA, PIO links and PIO GPIO inputs"
            }
            Self::SauAccessEnforcement => "SAU attribution is not enforced on memory accesses",
            Self::XipCacheUnmodelled => "XIP reads bypass the hardware cache",
            Self::DeterministicTrng => "TRNG entropy words come from a deterministic generator",
            Self::FirmwareTrace => {
                "Unsupported Arm debug or trace configuration, or ITM host recording full"
            }
            Self::UsbPhy => {
                "USB external PHY, digital pad routing, analogue settings and serial timing are outside the packet model"
            }
            Self::AuxCtrl => {
                "SYSCFG AUXCTRL clock switching, entropy mixing and OTP supply sensing are unmodelled"
            }
            Self::DebugPins => "DBGFORCE needs a host SW-DP for bit-level SWD transfers",
            Self::BusTiming => {
                "BUSCTRL samples bus transactions. Fetch width, non-QMI waits and grant timing are approximate"
            }
            Self::ClockGate => "This clock gate has no timing model",
            Self::DeepSleepAsSleep => {
                "SLEEPDEEP keeps SysTick running and SEVONPEND can still wake WFE"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LeniencyBits(u32);

impl LeniencyBits {
    pub fn record(&mut self, item: Leniency) {
        self.0 |= 1 << item as u8;
    }
    pub fn has(self, item: Leniency) -> bool {
        self.0 & (1 << item as u8) != 0
    }
    pub fn list(self) -> Vec<Leniency> {
        [
            Leniency::RomLookupIgnoresSecurity,
            Leniency::UartFallbackClock,
            Leniency::HostDrainBypassedWire,
            Leniency::ResetsAccessUngated,
            Leniency::PllInstantLock,
            Leniency::TimerWithoutTick,
            Leniency::FixedSysClock,
            Leniency::TickRateFixed,
            Leniency::PsmNotModelled,
            Leniency::AdcFixedClock,
            Leniency::CoreSightDreq,
            Leniency::AccessctrlEnforcement,
            Leniency::SauAccessEnforcement,
            Leniency::XipCacheUnmodelled,
            Leniency::DeterministicTrng,
            Leniency::DeepSleepAsSleep,
            Leniency::DebugPins,
            Leniency::BusTiming,
            Leniency::ClockGate,
            Leniency::UsbPhy,
            Leniency::FirmwareTrace,
            Leniency::AuxCtrl,
        ]
        .into_iter()
        .filter(|item| self.has(*item))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn records_once_and_lists_stably() {
        let mut bits = LeniencyBits::default();
        bits.record(Leniency::PllInstantLock);
        bits.record(Leniency::PllInstantLock);
        bits.record(Leniency::TickRateFixed);
        assert_eq!(
            bits.list(),
            vec![Leniency::PllInstantLock, Leniency::TickRateFixed]
        );
        assert!(bits.has(Leniency::PllInstantLock));
    }
}
