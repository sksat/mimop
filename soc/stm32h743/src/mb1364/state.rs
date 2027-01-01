use super::PinWiring;
use super::{Mb1364, Model};
use crate::{state::Stm32h743State, system::Stm32h743System};
use mimop::{
    board_io::GpioDrive,
    state::{SaveState, StateCodec, StateError, decode_state, encode_state_with},
};

const SCHEMA_VERSION: u32 = 36;

#[derive(serde::Serialize, serde::Deserialize)]
struct Mb1364State {
    components: Vec<(super::BusComponentSpec, u8)>,
    soc: Stm32h743State,
    upper_drive: GpioDrive,
    host_drive_mask: u64,
    host_adc: [Option<u32>; super::ADC_PADS.len()],
    host_drive_level: u64,
    button_pressed: bool,
    next_rx_start: u64,
}

impl<M: Model> SaveState for Mb1364<M> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        encode_state_with(
            mimop::state::StateMeta {
                id: M::BOARD_ID,
                variant: &mimop::state::variant_bytes(&M::PART)?,
                schema_version: SCHEMA_VERSION,
                firmware_fingerprint: self.firmware_fingerprint,
            },
            &Mb1364State {
                components: self.components.clone(),
                soc: self.system.to_state()?,
                upper_drive: self.upper_drive,
                host_drive_mask: self.host_drive.drive,
                host_adc: self.host_adc,
                host_drive_level: self.host_drive.level,
                button_pressed: self.button_pressed,
                next_rx_start: self.next_rx_start,
            },
            codec,
        )
    }
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (header, state): (_, Mb1364State) = decode_state(bytes, M::BOARD_ID, SCHEMA_VERSION)?;
        if state.upper_drive.drive & !super::UPPER != 0
            || state.upper_drive.level & !state.upper_drive.drive != 0
        {
            return Err(StateError::InvalidState("Invalid upper GPIO drive".into()));
        }

        if state.soc.part() != M::PART || header.variant != mimop::state::variant_bytes(&M::PART)? {
            return Err(StateError::InvalidState(format!(
                "STM32 part mismatch for {}",
                M::BOARD_ID
            )));
        }
        if state.soc.package() != crate::Package::Lqfp144 {
            return Err(StateError::InvalidState("Nucleo package mismatch".into()));
        }
        if !matches!(state.soc.hse_hz(), None | Some(super::HSE_HZ)) {
            return Err(StateError::InvalidState("Nucleo HSE frequency".into()));
        }
        if state.host_adc.iter().flatten().any(|&mv| mv > 3300) {
            return Err(StateError::InvalidState(
                "Nucleo ADC voltage exceeds 3300 mV".into(),
            ));
        }
        let system = Stm32h743System::from_state(state.soc)?;
        if system.bus().ethernet_pads() != self.system.bus().ethernet_pads() {
            return Err(StateError::InvalidState("Nucleo RMII wiring".into()));
        }
        let restored = Self {
            model: std::marker::PhantomData,
            components: state.components,
            system,
            host_adc: state.host_adc,
            upper_drive: state.upper_drive,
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
    use crate::{Config, Package, Part};
    let mut board = super::Mb1364::<H753>::new();
    board.system = Stm32h743System::with_config(Config {
        part: Part::H753,
        package: Package::Tfbga240,
        hse_hz: Some(super::HSE_HZ),
        hse_bypass: true,
        lse_hz: Some(super::LSE_HZ),
    });
    board.system.bus_mut().attach_ethernet(super::RMII, 0);
    let bytes = board.save_state().unwrap();
    assert!(
        matches!(board.restore_state(&bytes), Err(StateError::InvalidState(msg)) if msg.contains("package"))
    );
}

#[test]
fn rejects_invalid_host_voltage() {
    let mut b = super::Mb1364::<H743>::new();
    b.host_adc[0] = Some(3301);
    let invalid = b.save_state().unwrap();
    b.host_adc[0] = None;
    assert!(
        matches!(b.restore_state(&invalid),Err(StateError::InvalidState(msg)) if msg.contains("3300"))
    );
    assert_eq!(b.host_adc[0], None);
}

#[cfg(test)]
enum H743 {}
#[cfg(test)]
impl Model for H743 {
    const PART: crate::Part = crate::Part::H743;
    const BOARD_ID: &'static str = "test";
}

#[cfg(test)]
enum H753 {}
#[cfg(test)]
impl Model for H753 {
    const PART: crate::Part = crate::Part::H753;
    const BOARD_ID: &'static str = "test";
}

#[test]
fn custom_wiring_can_leave_the_phy_disconnected() {
    use mimop::board::BoardInput;
    struct Bare;
    impl Model for Bare {
        const PART: crate::Part = crate::Part::H743;
        const BOARD_ID: &'static str = "bare";
    }
    let mut board = super::Mb1364::<Bare>::new();
    assert!(!board.input_capabilities().ethernet);
    assert!(board.ethernet().is_none());
    assert!(board.fork().unwrap().ethernet().is_none());
}
