pub mod pico;

use std::marker::PhantomData;

use essiun_core::time::Tick;

use crate::system::Rp2040System;

/// Static board profile defining fixed wiring, pin mapping, and board-specific
/// behavior hooks. Implemented as zero-sized structs with `const` data for
/// static WASM embedding (DESIGN.md §7.1).
///
/// Behavior hooks (`led_on`, `apply_usb_attached`) allow board-specific logic:
/// - Pico: LED = resolved GPIO25, VBUS sense = GPIO24
/// - Pico W (future): LED via CYW43 WL_GPIO0, VBUS sense via WL_GPIO2
pub trait BoardProfile {
    const NAME: &'static str;
    /// Informational only — actual XIP size is hardcoded in SoC bus (2MB).
    /// Will be plumbed to SoC constructor when custom boards need different sizes.
    const FLASH_SIZE: usize;
    const PIN_MAP: &'static [PinMapping];

    /// Query LED state from system. Board-specific implementation.
    /// Returns post-step observation (may be stale between steps).
    fn led_on(system: &Rp2040System) -> bool;

    /// Apply USB attach state to system. Board-specific implementation.
    /// Eagerly propagates via board_gpio_input for immediate visibility.
    fn apply_usb_attached(system: &mut Rp2040System, attached: bool);
}

/// Physical pin function on a board header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinFunction {
    /// General-purpose GPIO pin.
    Gpio(u8),
    /// GPIO pin with ADC capability. (gpio_number, adc_channel)
    GpioAdc(u8, u8),
    /// 3.3V power output.
    Power3v3,
    /// 3.3V regulator enable (input, active high).
    Power3v3En,
    /// VSYS power input (1.8V–5.5V).
    PowerVsys,
    /// USB VBUS (5V).
    Vbus,
    /// Ground.
    Gnd,
    /// RUN pin (active-low reset).
    Run,
    /// ADC voltage reference.
    AdcVref,
}

/// Mapping from physical header pin number to its function.
#[derive(Debug, Clone, Copy)]
pub struct PinMapping {
    pub physical_pin: u8,
    pub function: PinFunction,
}

/// Board-level system wrapper around `Rp2040System`.
///
/// Adds board-specific state (BOOTSEL, USB attach) and convenience methods
/// (LED observation). Does NOT replace `Rp2040System` — existing code can
/// continue using the SoC layer directly.
///
/// Uses explicit delegation rather than `Deref` to maintain board-level
/// boundary and prevent accidental invariant violations.
pub struct BoardSystem<P: BoardProfile> {
    system: Rp2040System,
    bootsel_pressed: bool,
    usb_attached: bool,
    _profile: PhantomData<P>,
}

impl<P: BoardProfile> BoardSystem<P> {
    pub fn new() -> Self {
        Self {
            system: Rp2040System::new(),
            bootsel_pressed: false,
            usb_attached: false,
            _profile: PhantomData,
        }
    }

    // --- Board-specific queries ---

    /// Query LED state. Post-step observation (may be stale between steps).
    pub fn led_on(&self) -> bool {
        P::led_on(&self.system)
    }

    /// Query BOOTSEL button state.
    /// Phase D: stored boolean only, no SoC-visible effect.
    /// QSPI_SS impact and USB boot mode deferred to Phase I.
    pub fn bootsel_pressed(&self) -> bool {
        self.bootsel_pressed
    }

    /// Query USB attach state.
    pub fn usb_attached(&self) -> bool {
        self.usb_attached
    }

    // --- Board-specific setters ---

    /// Set BOOTSEL button state.
    /// Phase D: stored boolean only, no SoC-visible effect.
    pub fn set_bootsel(&mut self, pressed: bool) {
        self.bootsel_pressed = pressed;
    }

    /// Set USB attach state. Eagerly propagates to SoC via board profile hook.
    pub fn set_usb_attached(&mut self, attached: bool) {
        self.usb_attached = attached;
        P::apply_usb_attached(&mut self.system, attached);
    }

    // --- SoC access ---

    /// Read-only access to the underlying SoC system.
    pub fn soc(&self) -> &Rp2040System {
        &self.system
    }

    /// Mutable access to the underlying SoC system.
    /// Escape hatch: board state consistency is the caller's responsibility.
    /// Calling `set_gpio_input()` directly may conflict with `board_gpio_input`.
    pub fn soc_mut(&mut self) -> &mut Rp2040System {
        &mut self.system
    }

    // --- Delegated SoC methods ---

    pub fn load_elf(
        &mut self,
        elf_data: &[u8],
    ) -> Result<crate::elf::ElfLoadResult, crate::elf::ElfError> {
        self.system.load_elf(elf_data)
    }

    pub fn step_one(&mut self) -> Option<Tick> {
        self.system.step_one()
    }

    pub fn run_until(&mut self, limit: Tick) {
        self.system.run_until(limit);
    }

    pub fn run_until_with<F>(&mut self, limit: Tick, observer: F)
    where
        F: FnMut(&Rp2040System),
    {
        self.system.run_until_with(limit, observer);
    }

    pub fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    pub fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    /// Inject external GPIO input (test/external circuit layer).
    /// Does NOT conflict with board-level GPIO input.
    pub fn set_gpio_input(&mut self, value: u32) {
        self.system.set_gpio_input(value);
    }
}

impl<P: BoardProfile> Default for BoardSystem<P> {
    fn default() -> Self {
        Self::new()
    }
}

/// Type alias for Raspberry Pi Pico board system.
pub type PicoSystem = BoardSystem<pico::PicoProfile>;
