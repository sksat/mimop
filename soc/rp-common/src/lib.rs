//! Shared Raspberry Pi RP-family SoC building blocks.
//!
//! Includes PL011, PL022 and DesignWare I2C and SSI.

pub mod adc;
pub mod bus;
pub mod busctrl;
pub mod clock_gates;
pub mod dma;
pub mod elf;
pub mod rosc;
pub mod sys_clock;
pub mod syscfg;
pub mod timer;
pub use mimop::errata;
pub mod gpio;
pub mod interp;
pub mod io_bank;
pub mod lenient_mmio;
pub mod memory;
pub mod multicore;
pub mod pads;
pub mod pin_functions;
pub mod pio;
pub mod pwm;
pub mod spi;
pub mod uart;
pub mod usb;
pub mod write_kind;

pub mod dw_apb_i2c;
pub mod dw_apb_ssi;
pub mod pl011;
pub mod pl022;
/// MMIO register block interface. All MMIO peripherals implement this.
pub trait MmioRegisterBlock {
    /// Read a 32-bit register at the given offset from the peripheral base.
    fn read_reg(&self, offset: u32) -> u32;

    /// Write a 32-bit value to a register at the given offset.
    fn write_reg(&mut self, offset: u32, value: u32);
}

/// Interrupt source interface. Returns a bitmask of pending IRQ lines.
pub trait InterruptSource {
    /// Pending IRQ bits (masked: raw & mask). Bit layout is IP-specific.
    fn pending_irq_bits(&self) -> u32;
}

/// DMA request source interface.
pub trait DreqSource {
    /// TX FIFO has space — DMA can write.
    fn tx_dreq(&self) -> bool;

    /// RX FIFO has data — DMA can read.
    fn rx_dreq(&self) -> bool;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Dormant {
    #[default]
    Running,
    Xosc,
    Rosc,
    Starting(u64),
    PowerDown,
    /// `clk_sys` has no running source. The clocks change next at this tick.
    ClockLost(u64),
    /// The board keeps the chip in reset or without power.
    Held(Held),
}
/// What holds a chip, from the pins of the board.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Held {
    pub run: bool,
    pub enable: bool,
    /// The chip had no power since it last ran.
    pub cold: bool,
}
/// A board pin that stops the chip while it is low.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldPin {
    /// The reset input of the chip.
    Run,
    /// The enable input of the regulator that supplies the chip.
    Enable,
}
impl HoldPin {
    /// The name of the button that pulls this pin low.
    pub fn button(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Enable => "3v3_en",
        }
    }
    pub fn from_button(name: &str) -> Option<Self> {
        [Self::Run, Self::Enable]
            .into_iter()
            .find(|pin| name.eq_ignore_ascii_case(pin.button()))
    }
}
/// What a chip does when one of its [`HoldPin`]s changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldChange {
    None,
    /// The reset starts or ends, and the chip stays in the given state.
    Reset(Dormant),
    /// The chip loses its memory first.
    PowerLoss(Dormant),
}
impl Dormant {
    pub fn held(self) -> bool {
        matches!(self, Self::Held(_))
    }
    pub fn holds(self, pin: HoldPin) -> bool {
        match (self, pin) {
            (Self::Held(held), HoldPin::Run) => held.run,
            (Self::Held(held), HoldPin::Enable) => held.enable,
            _ => false,
        }
    }
    pub fn hold(self, pin: HoldPin, low: bool) -> HoldChange {
        let old = match self {
            Self::Held(held) => held,
            _ => Held::default(),
        };
        let mut new = old;
        match pin {
            HoldPin::Run => new.run = low,
            HoldPin::Enable => new.enable = low,
        }
        new.cold |= new.enable;
        if new == old {
            HoldChange::None
        } else if !new.run && !new.enable {
            HoldChange::Reset(Self::Running)
        } else if new.cold && !old.cold {
            HoldChange::PowerLoss(Self::Held(new))
        } else {
            HoldChange::Reset(Self::Held(new))
        }
    }
    pub const HELD: &'static str =
        "the RUN or 3V3_EN pin is low. The chip starts when the pin is released";
    pub const CLOCK_LOST: &'static str = "clk_sys is stopped because its source is not running. Only a reset with RUN or a power cycle restarts the chip";
    pub const EXTERNAL_WAIT: &'static str = "DORMANT waiting for external input. Debugger power requests are unsupported, watchdog clock stopped";
    pub fn waiting(self) -> bool {
        matches!(self, Self::Xosc | Self::Rosc)
    }
}
pub mod xip;
