//! SIO-driven GPIO pin state shared by RP-family SoCs.
//!
//! One `GpioState` models a 32-pin bank. RP2040 uses a single bank
//! (GPIO0-29); RP2350 instantiates one per register window (GPIO_OUT/...
//! for pins 0-31, GPIO_HI_OUT/... for pins 32-47 + QSPI), matching the
//! hardware's split 32-bit registers instead of widening to u64.

/// GPIO pin state (output, output-enable, input).
///
/// Provides typed accessors for per-pin queries instead of raw `u32` bit manipulation.
/// RP2040 has GPIO0-29 (30 pins).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct GpioState {
    out: u32,
    oe: u32,
    input: u32,
}

impl GpioState {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    // --- Getters ---

    #[inline]
    pub fn out(&self) -> u32 {
        self.out
    }

    #[inline]
    pub fn oe(&self) -> u32 {
        self.oe
    }

    #[inline]
    pub fn input(&self) -> u32 {
        self.input
    }

    // --- Direct setters ---

    #[inline]
    pub fn set_out(&mut self, value: u32) {
        self.out = value;
    }

    #[inline]
    pub fn set_oe(&mut self, value: u32) {
        self.oe = value;
    }

    #[inline]
    pub fn set_input(&mut self, value: u32) {
        self.input = value;
    }

    // --- Bitwise operations (for SIO SET/CLR/XOR registers) ---

    #[inline]
    pub fn set_out_bits(&mut self, mask: u32) {
        self.out |= mask;
    }

    #[inline]
    pub fn clr_out_bits(&mut self, mask: u32) {
        self.out &= !mask;
    }

    #[inline]
    pub fn xor_out_bits(&mut self, mask: u32) {
        self.out ^= mask;
    }

    #[inline]
    pub fn set_oe_bits(&mut self, mask: u32) {
        self.oe |= mask;
    }

    #[inline]
    pub fn clr_oe_bits(&mut self, mask: u32) {
        self.oe &= !mask;
    }

    #[inline]
    pub fn xor_oe_bits(&mut self, mask: u32) {
        self.oe ^= mask;
    }

    // --- Per-pin queries ---

    /// Returns true if the output bit for `pin` is set.
    #[inline]
    pub fn pin_out(&self, pin: u8) -> bool {
        self.out & (1 << pin) != 0
    }

    /// Returns true if the output-enable bit for `pin` is set.
    #[inline]
    pub fn pin_oe(&self, pin: u8) -> bool {
        self.oe & (1 << pin) != 0
    }

    /// Returns true if the input bit for `pin` is set.
    #[inline]
    pub fn pin_in(&self, pin: u8) -> bool {
        self.input & (1 << pin) != 0
    }

    /// Returns true if the pin is configured as output AND driven high.
    #[inline]
    pub fn is_output_high(&self, pin: u8) -> bool {
        self.pin_oe(pin) && self.pin_out(pin)
    }
}
