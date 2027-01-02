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
}
impl Dormant {
    pub const CLOCK_LOST: &'static str = "clk_sys is stopped because its source is not running. Only a reset with RUN or a power cycle restarts the chip";
    pub const EXTERNAL_WAIT: &'static str = "DORMANT waiting for external input. Debugger power requests are unsupported, watchdog clock stopped";
    pub fn waiting(self) -> bool {
        matches!(self, Self::Xosc | Self::Rosc)
    }
}
pub mod xip;
