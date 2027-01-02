//! Pico board state. Circuit components have mutable runtime state, so attached circuits are rejected.

use crate::bootrom::BootMode;
use crate::state::Rp2040State;
use crate::system::Rp2040System;
use mimop::board_io::GpioDrive;
use mimop::state::{SaveState, StateCodec, StateError, decode_state, encode_state_with};

use super::{Board, Wiring};

#[derive(serde::Serialize, serde::Deserialize)]
struct PicoState {
    soc: Rp2040State,
    companion: Option<Box<Rp2040State>>,
    bootsel_pressed: bool,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: [Option<u32>; 4],
}

impl<W: Wiring> Board<W> {
    pub fn state_boot_rom_sha256(bytes: &[u8]) -> Result<Option<[u8; 32]>, StateError> {
        let (_, state): (_, PicoState) = decode_state(bytes, W::STATE_ID, W::SCHEMA_VERSION)?;
        Ok(state.soc.boot_rom_sha256())
    }
}

impl<W: Wiring> SaveState for Board<W> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            companion,
            wired: _, // set again before each run
            wiring: _,
            config: _,
            firmware_fingerprint,
            system,
            bootsel_pressed,
            circuit,
            host_drive,
            host_adc,
            button_labels,
        } = self;
        if circuit.is_some() {
            return Err(StateError::Unsupported(
                "an external circuit is attached".into(),
            ));
        }
        // Button labels describe circuit components; without a circuit they have no meaning.
        debug_assert!(button_labels.is_empty());
        encode_state_with(
            mimop::state::StateMeta {
                id: mimop::board::Board::state_id(self),
                variant: &mimop::state::variant_bytes(&(system.variant(), system.errata()))?,
                schema_version: W::SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &PicoState {
                companion: companion.as_ref().map(|c| Box::new(c.device.to_state())),
                soc: system.to_state(),
                bootsel_pressed: *bootsel_pressed,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        if self.circuit.is_some() {
            return Err(StateError::Unsupported(
                "an external circuit is attached".into(),
            ));
        }
        let (header, state): (_, PicoState) = decode_state(
            bytes,
            mimop::board::Board::state_id(self),
            W::SCHEMA_VERSION,
        )?;
        let PicoState {
            companion,
            soc,
            bootsel_pressed,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let boot_rom = match self.system.boot_mode() {
            BootMode::RomFlash(rom) => Some(rom),
            BootMode::DirectElf => None,
        };
        let mut system = Rp2040System::from_state(soc, boot_rom)?;
        if system.flash_chip() != self.system.flash_chip() {
            return Err(StateError::InvalidState(
                "the state has another flash chip".into(),
            ));
        }
        if !system.periph.strips.same_board(&self.system.periph.strips) {
            return Err(StateError::InvalidState(
                "the state has other LEDs on the board".into(),
            ));
        }
        if header.variant != mimop::state::variant_bytes(&(system.variant(), system.errata()))? {
            return Err(StateError::InvalidState("variant header mismatch".into()));
        }
        if system.bootsel() != bootsel_pressed {
            return Err(StateError::InvalidState(
                "Pico BOOTSEL input differs from SoC".into(),
            ));
        }
        if mimop_rp_common::usb::Participant::link(&mut system).paired_host() != companion.is_some()
        {
            return Err(StateError::InvalidState("USB companion mismatch".into()));
        }
        let companion = if let Some(saved) = companion {
            let device = Rp2040System::from_state(*saved, None)?;
            Some(Box::new(
                mimop_rp_common::usb::Companion::resume(&mut system, device)
                    .map_err(|e| StateError::InvalidState(e.into()))?,
            ))
        } else {
            None
        };
        *self = Self {
            wired: None,
            companion,
            wiring: std::marker::PhantomData,
            config: self.config.clone(),
            firmware_fingerprint: header.firmware_fingerprint,
            system,
            bootsel_pressed,
            circuit: None,
            host_drive: GpioDrive {
                drive: host_drive_mask,
                level: host_drive_level,
            },
            host_adc,
            button_labels: Vec::new(),
        };
        Ok(())
    }
}

impl<W: Wiring> Board<W> {
    /// Make an independent copy, retaining software breakpoints, their next ID,
    /// and the skip-once resume hint. A saved state file excludes these host values.
    pub fn fork(&self) -> Result<Self, StateError> {
        let bytes = self.save_state()?;
        let system = self.system.fork()?;
        let mut fork = Self::new();
        fork.system
            .set_boot_mode(self.system.boot_mode().clone())
            .map_err(StateError::InvalidState)?;
        fork.config = self.config.clone();
        fork.restore_state(&bytes)?;
        fork.system = system;
        Ok(fork)
    }
}
