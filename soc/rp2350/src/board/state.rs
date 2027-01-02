//! Pico2 board state.
use super::{Board, Wiring};
use crate::state::Rp2350State;
use crate::system::Rp2350System;
use mimop::board_io::GpioDrive;
use mimop::state::{SaveState, StateCodec, StateError, decode_state, encode_state_with};

#[derive(serde::Serialize, serde::Deserialize)]
struct BoardState<A> {
    soc: Rp2350State,
    companion: Option<Box<Rp2350State>>,
    host_drive_mask: u64,
    host_drive_level: u64,
    host_adc: A,
}

impl<W: Wiring> Board<W> {
    pub fn state_boot_rom_sha256(bytes: &[u8]) -> Result<Option<[u8; 32]>, StateError> {
        let (_, state): (_, BoardState<W::Adc>) =
            decode_state(bytes, W::STATE_ID, W::SCHEMA_VERSION)?;
        Ok(state.soc.boot_rom_sha256())
    }
}

impl<W: Wiring> SaveState for Board<W> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        let Self {
            companion,
            wiring: _,
            config: _,
            firmware_fingerprint,
            system,
            host_drive,
            host_adc,
        } = self;
        encode_state_with(
            mimop::state::StateMeta {
                id: mimop::board::Board::state_id(self),
                variant: &mimop::state::variant_bytes(&(system.variant(), system.errata()))?,
                schema_version: W::SCHEMA_VERSION,
                firmware_fingerprint: *firmware_fingerprint,
            },
            &BoardState {
                companion: companion
                    .as_ref()
                    .map(|c| c.device.to_state().map(Box::new))
                    .transpose()?,
                soc: system.to_state()?,
                host_drive_mask: host_drive.drive,
                host_drive_level: host_drive.level,
                host_adc: *host_adc,
            },
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, BoardState<W::Adc>) = decode_state(
            bytes,
            mimop::board::Board::state_id(self),
            W::SCHEMA_VERSION,
        )?;
        let BoardState {
            companion,
            soc,
            host_drive_mask,
            host_drive_level,
            host_adc,
        } = state;
        let rom = match self.system.boot_mode() {
            crate::bootrom::BootMode::RomFlash(rom) => Some(rom),
            crate::bootrom::BootMode::DirectElf => None,
        };
        let mut system = Rp2350System::from_state_with_rom(soc, rom)?;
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
        if mimop_rp_common::usb::Participant::link(&mut system).paired_host() != companion.is_some()
        {
            return Err(StateError::InvalidState("USB companion mismatch".into()));
        }
        let companion = if let Some(saved) = companion {
            let device = Rp2350System::from_state_with_rom(*saved, None)?;
            Some(Box::new(
                mimop_rp_common::usb::Companion::resume(&mut system, device)
                    .map_err(|e| StateError::InvalidState(e.into()))?,
            ))
        } else {
            None
        };
        *self = Self {
            companion,
            wiring: std::marker::PhantomData,
            config: self.config.clone(),
            firmware_fingerprint: header.firmware_fingerprint,
            system,
            host_drive: GpioDrive {
                drive: host_drive_mask,
                level: host_drive_level,
            },
            host_adc,
        };
        Ok(())
    }
}

impl<W: Wiring> Board<W> {
    pub fn fork(&self) -> Result<Self, StateError> {
        let bytes = self.save_state()?;
        let mut fork = Self::with_errata(self.system.errata_config())
            .map_err(|e| StateError::InvalidState(e.to_string()))?;
        if let crate::bootrom::BootMode::RomFlash(rom) = self.system.boot_mode() {
            fork.system
                .set_boot_mode(crate::bootrom::BootMode::RomFlash(rom.clone()))
                .map_err(StateError::InvalidState)?;
        }
        fork.config = self.config.clone();
        fork.restore_state(&bytes)?;
        Ok(fork)
    }
}
