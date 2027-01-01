//! Explicitly reported RP2040 model deviations.

/// The numbers are bit positions in saved states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Leniency {
    MissingGpin = 0,
    DebugPins = 1,
    BusTiming = 2,
    UsbPhy = 4,
    UartFallbackClock = 5,
    TimerWithoutWatchdogTick = 6,
    SysTickWithoutWatchdogTick = 7,
    HostDrainBypassedWire = 8,
    ResetsAccessUngated = 10,
    UnreliableBadwrite = 11,
    UnreliableCount = 12,
    RoscStub = 13,
    FrequencyCounter = 14,
}

impl Leniency {
    pub fn description(self) -> &'static str {
        match self {
            Self::MissingGpin => {
                "RTC stopped because CLK_GPIN has no host frequency. Use Rp2040System::set_gpin_hz"
            }
            Self::UsbPhy => {
                "USB external PHY, digital pad routing, analogue settings and serial timing are outside the packet model"
            }
            Self::DebugPins => "DBGFORCE needs a host SW-DP for bit-level SWD transfers",
            Self::BusTiming => {
                "BUSCTRL samples bus transactions. Fetch width, downstream waits and grant timing are approximate"
            }
            Self::UartFallbackClock => "UART uses 48 MHz fallback because clk_peri is unavailable",
            Self::TimerWithoutWatchdogTick => {
                "TIMER and WATCHDOG count at 1 MHz without a configured watchdog tick"
            }
            Self::SysTickWithoutWatchdogTick => {
                "SysTick uses a fixed 1 us reference clock without a configured watchdog tick"
            }
            Self::HostDrainBypassedWire => {
                "host drain returned pending UART bytes without wire timing"
            }
            Self::FrequencyCounter => "FC0 waiting for an available source and nonzero FC0_REF_KHZ",
            Self::RoscStub => "ROSC COUNT and STATUS use register storage only",
            Self::UnreliableCount => {
                "RP2040-E7: OSC COUNT is unreliable on hardware, no error magnitude specified"
            }
            Self::UnreliableBadwrite => {
                "RP2040-E10: ROSC STATUS.BADWRITE is unreliable on hardware"
            }
            Self::ResetsAccessUngated => "RESETS does not gate peripheral register access",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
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
            Leniency::UartFallbackClock,
            Leniency::TimerWithoutWatchdogTick,
            Leniency::SysTickWithoutWatchdogTick,
            Leniency::HostDrainBypassedWire,
            Leniency::ResetsAccessUngated,
            Leniency::UnreliableBadwrite,
            Leniency::UnreliableCount,
            Leniency::RoscStub,
            Leniency::FrequencyCounter,
            Leniency::DebugPins,
            Leniency::BusTiming,
            Leniency::UsbPhy,
            Leniency::MissingGpin,
        ]
        .into_iter()
        .filter(|item| self.has(*item))
        .collect()
    }
}
