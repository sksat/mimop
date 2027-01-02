//! Version 10 ATmega328P architectural state.
use crate::{
    adc::AvrAdc,
    analog_comparator::AvrAnalogComparator,
    bus::Atmega328pBus,
    cpu::state::AvrCpuState,
    eeprom::AvrEeprom,
    extint::AvrExtInt,
    gpio::AvrGpio,
    spi::AvrSpi,
    timer::{Timer8, Timer16},
    twi::AvrTwi,
    usart::AvrUsart,
    watchdog::AvrWatchdog,
};
use mimop::time::Tick;

pub const ATMEGA328P_STATE_SCHEMA_VERSION: u32 = 10;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Atmega328pState {
    pub(crate) silicon: crate::errata::Silicon,
    pub(crate) cpu: AvrCpuState,
    pub(crate) flash: Vec<u8>,
    pub(crate) flash_controller: crate::flash_controller::AvrFlashController,
    pub(crate) bus: Atmega328pBus,
    pub(crate) gpio: AvrGpio,
    pub(crate) usart0: AvrUsart,
    pub(crate) timer0: Timer8,
    pub(crate) timer1: Timer16,
    pub(crate) timer2: Timer8,
    pub(crate) adc: AvrAdc,
    pub(crate) ac: AvrAnalogComparator,
    pub(crate) spi: AvrSpi,
    pub(crate) twi: AvrTwi,
    pub(crate) wired: Vec<(mimop::bus_component::BusComponentSpec, u8)>,
    pub(crate) eeprom: AvrEeprom,
    pub(crate) extint: AvrExtInt,
    pub(crate) wdt: AvrWatchdog,
    pub(crate) current_tick: Tick,
    pub(crate) halted: bool,
    pub(crate) halt_reason: Option<String>,
    pub(crate) power: crate::system::Power,
    pub(crate) irq_inhibit: bool,
    pub(crate) timer1_tcnt_h_snap: u8,
    pub(crate) timer1_icr_h_snap: u8,
    pub(crate) adc_result_snap: u16,
    pub(crate) spi_spsr_snap: u8,
}

#[cfg(test)]
mod tests {
    use mimop::state::StateError;

    #[test]
    fn rejects_wrong_flash_geometry() {
        let mut state = crate::system::Atmega328pSystem::new().to_state().unwrap();
        state.flash.pop();
        assert!(matches!(
            crate::system::Atmega328pSystem::from_state(state),
            Err(StateError::InvalidState(_))
        ));
    }
}
