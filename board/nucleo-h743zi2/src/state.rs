use crate::PinWiring;
use crate::{Mb1364, Model};
use essiun_core::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};
use essiun_stm32h743::{state::Stm32h743State, system::Stm32h743System};

const SCHEMA_VERSION: u32 = 13;

#[derive(serde::Serialize, serde::Deserialize)]
struct Mb1364State {
    devices: Vec<(crate::BusDeviceSpec, u8)>,
    soc: Stm32h743State,
    host_drive_mask: u64,
    host_drive_level: u64,
    button_pressed: bool,
    next_rx_start: u64,
}

impl<M: Model> SaveState for Mb1364<M> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        encode_state_with(
            essiun_core::state::StateMeta {
                id: M::BOARD_ID,
                variant: &essiun_core::state::variant_bytes(&M::PART)?,
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: self.firmware_fingerprint,
            },
            &Mb1364State {
                devices: self.devices.clone(),
                soc: self.system.to_state()?,
                host_drive_mask: self.host_drive.drive,
                host_drive_level: self.host_drive.level,
                button_pressed: self.button_pressed,
                next_rx_start: self.next_rx_start,
            },
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, Mb1364State) = decode_state(bytes, M::BOARD_ID, SCHEMA_VERSION)?;
        if state.soc.part() != M::PART
            || header.variant != essiun_core::state::variant_bytes(&M::PART)?
        {
            return Err(StateError::InvalidState(format!(
                "STM32 part mismatch for {}",
                M::BOARD_ID
            )));
        }
        if state.soc.package() != essiun_stm32h743::Package::Lqfp144 {
            return Err(StateError::InvalidState("Nucleo package mismatch".into()));
        }
        if !matches!(state.soc.hse_hz(), None | Some(crate::HSE_HZ)) {
            return Err(StateError::InvalidState("Nucleo HSE frequency".into()));
        }
        let system = Stm32h743System::from_state(state.soc)?;
        if system.bus().ethernet_pads() != Some(crate::RMII) {
            return Err(StateError::InvalidState("Nucleo RMII wiring".into()));
        }
        let restored = Self {
            model: std::marker::PhantomData,
            devices: state.devices,
            system,
            host_drive: GpioDrive {
                drive: state.host_drive_mask,
                level: state.host_drive_level,
            },
            button_pressed: state.button_pressed,
            next_rx_start: state.next_rx_start,
            firmware_fingerprint: header.firmware_fingerprint,
        };
        restored
            .validate_wired()
            .map_err(StateError::InvalidState)?;
        *self = restored;
        Ok(())
    }
}

impl<M: Model> Mb1364<M> {
    pub fn fork(&self) -> Result<Self, StateError> {
        let mut copy = Self::new();
        copy.restore_state(&self.save_state()?)?;
        Ok(copy)
    }
}

#[test]
fn rejects_tfbga240() {
    use essiun_stm32h743::{Config, Package, Part};
    let mut board = crate::NucleoH753ziSystem::new();
    board.system = Stm32h743System::with_config(Config {
        part: Part::H753,
        package: Package::Tfbga240,
        hse_hz: Some(crate::HSE_HZ),
        hse_bypass: true,
        lse_hz: Some(crate::LSE_HZ),
    });
    board.system.bus_mut().attach_ethernet(crate::RMII, 0);
    let bytes = board.save_state().unwrap();
    assert!(
        matches!(board.restore_state(&bytes), Err(StateError::InvalidState(msg)) if msg.contains("package"))
    );
}
