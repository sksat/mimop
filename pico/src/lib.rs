//! Raspberry Pi Pico board profile for the essiun RP2040 emulator.
//!
//! This crate provides `PicoSystem`, a board-level wrapper around `Rp2040System`
//! with Pico-specific fixed wiring: LED on GPIO25, VBUS sense on GPIO24,
//! 40-pin header mapping, and BOOTSEL state.
//!
//! Runtime behavior (LED observation, USB attach) is owned by `PicoSystem`,
//! NOT by the shared `BoardMeta` trait — different boards implement these
//! differently (e.g., Pico W uses CYW43 for LED and VBUS sense).

pub use essiun_core::time::Tick;
pub use essiun_rp2040 as rp2040;

use essiun_rp2040::board::{BoardMeta, PinFunction, PinMapping};
use essiun_rp2040::system::Rp2040System;

// --- Pico constants ---

const LED_GPIO: u8 = 25;
const VBUS_SENSE_GPIO: u8 = 24;

// --- PicoMeta: static board metadata ---

/// Static metadata for the Raspberry Pi Pico board.
pub struct PicoMeta;

impl BoardMeta for PicoMeta {
    const NAME: &'static str = "Raspberry Pi Pico";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    // Pico 40-pin header mapping (from official Pico datasheet).
    // Physical pins 1-40, left side odd (1,3,...,39), right side even (2,4,...,40).
    const PIN_MAP: &'static [PinMapping] = &[
        PinMapping {
            physical_pin: 1,
            function: PinFunction::Gpio(0),
        },
        PinMapping {
            physical_pin: 2,
            function: PinFunction::Gpio(1),
        },
        PinMapping {
            physical_pin: 3,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 4,
            function: PinFunction::Gpio(2),
        },
        PinMapping {
            physical_pin: 5,
            function: PinFunction::Gpio(3),
        },
        PinMapping {
            physical_pin: 6,
            function: PinFunction::Gpio(4),
        },
        PinMapping {
            physical_pin: 7,
            function: PinFunction::Gpio(5),
        },
        PinMapping {
            physical_pin: 8,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 9,
            function: PinFunction::Gpio(6),
        },
        PinMapping {
            physical_pin: 10,
            function: PinFunction::Gpio(7),
        },
        PinMapping {
            physical_pin: 11,
            function: PinFunction::Gpio(8),
        },
        PinMapping {
            physical_pin: 12,
            function: PinFunction::Gpio(9),
        },
        PinMapping {
            physical_pin: 13,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 14,
            function: PinFunction::Gpio(10),
        },
        PinMapping {
            physical_pin: 15,
            function: PinFunction::Gpio(11),
        },
        PinMapping {
            physical_pin: 16,
            function: PinFunction::Gpio(12),
        },
        PinMapping {
            physical_pin: 17,
            function: PinFunction::Gpio(13),
        },
        PinMapping {
            physical_pin: 18,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 19,
            function: PinFunction::Gpio(14),
        },
        PinMapping {
            physical_pin: 20,
            function: PinFunction::Gpio(15),
        },
        PinMapping {
            physical_pin: 21,
            function: PinFunction::Gpio(16),
        },
        PinMapping {
            physical_pin: 22,
            function: PinFunction::Gpio(17),
        },
        PinMapping {
            physical_pin: 23,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 24,
            function: PinFunction::Gpio(18),
        },
        PinMapping {
            physical_pin: 25,
            function: PinFunction::Gpio(19),
        },
        PinMapping {
            physical_pin: 26,
            function: PinFunction::Gpio(20),
        },
        PinMapping {
            physical_pin: 27,
            function: PinFunction::Gpio(21),
        },
        PinMapping {
            physical_pin: 28,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 29,
            function: PinFunction::Gpio(22),
        },
        PinMapping {
            physical_pin: 30,
            function: PinFunction::Run,
        },
        PinMapping {
            physical_pin: 31,
            function: PinFunction::GpioAdc(26, 0),
        },
        PinMapping {
            physical_pin: 32,
            function: PinFunction::GpioAdc(27, 1),
        },
        PinMapping {
            physical_pin: 33,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 34,
            function: PinFunction::GpioAdc(28, 2),
        },
        PinMapping {
            physical_pin: 35,
            function: PinFunction::AdcVref,
        },
        PinMapping {
            physical_pin: 36,
            function: PinFunction::Power3v3,
        },
        PinMapping {
            physical_pin: 37,
            function: PinFunction::Power3v3En,
        },
        PinMapping {
            physical_pin: 38,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 39,
            function: PinFunction::PowerVsys,
        },
        PinMapping {
            physical_pin: 40,
            function: PinFunction::Vbus,
        },
    ];
}

// --- PicoSystem: board-level runtime wrapper ---

/// Raspberry Pi Pico board system.
///
/// Wraps `Rp2040System` with Pico-specific runtime state and behavior:
/// - LED observation via resolved GPIO25
/// - USB VBUS sense via GPIO24 board input injection
/// - BOOTSEL button state (stored, no SoC effect yet)
///
/// Uses explicit delegation (not `Deref`) to maintain board-level boundary.
/// `soc()` / `soc_mut()` provide escape hatches for direct SoC access.
pub struct PicoSystem {
    system: Rp2040System,
    bootsel_pressed: bool,
    usb_attached: bool,
}

impl PicoSystem {
    pub fn new() -> Self {
        Self {
            system: Rp2040System::new(),
            bootsel_pressed: false,
            usb_attached: false,
        }
    }

    // --- Pico-specific queries ---

    /// Query LED state. On Pico, the LED is directly connected to GPIO25.
    /// Returns post-step observation (may be stale between steps).
    pub fn led_on(&self) -> bool {
        self.system.resolved_gpio.is_output_high(LED_GPIO)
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

    // --- Pico-specific setters ---

    /// Set BOOTSEL button state.
    /// Phase D: stored boolean only, no SoC-visible effect.
    pub fn set_bootsel(&mut self, pressed: bool) {
        self.bootsel_pressed = pressed;
    }

    /// Set USB attach state. On Pico, VBUS sense is on GPIO24.
    /// Eagerly propagates to SoC via board GPIO input injection.
    pub fn set_usb_attached(&mut self, attached: bool) {
        self.usb_attached = attached;
        let mask = 1u32 << VBUS_SENSE_GPIO;
        let value = if attached { mask } else { 0 };
        self.system.update_board_gpio_input(mask, value);
    }

    // --- SoC access ---

    /// Read-only access to the underlying SoC system.
    pub fn soc(&self) -> &Rp2040System {
        &self.system
    }

    /// Mutable access to the underlying SoC system.
    /// Escape hatch: board state consistency is the caller's responsibility.
    pub fn soc_mut(&mut self) -> &mut Rp2040System {
        &mut self.system
    }

    // --- Delegated SoC methods ---

    pub fn load_elf(
        &mut self,
        elf_data: &[u8],
    ) -> Result<essiun_rp2040::elf::ElfLoadResult, essiun_rp2040::elf::ElfError> {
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
    /// Does NOT conflict with board-level GPIO input (separate layers, OR-merged).
    pub fn set_gpio_input(&mut self, value: u32) {
        self.system.set_gpio_input(value);
    }
}

impl Default for PicoSystem {
    fn default() -> Self {
        Self::new()
    }
}
