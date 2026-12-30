//! RP2350 IO_QSPI register block.
use mimop_rp_common::io_bank::QspiIo;

pub const BASE: u32 = 0x4003_0000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IoQspi {
    pub pins: QspiIo,
}

impl Default for IoQspi {
    fn default() -> Self {
        // §5.2.2 prepares flash pins for image boot, leaving USB disconnected.
        let mut pins = QspiIo::new(8, &super::pads::QSPI_BOOT);
        for pin in 2..8 {
            pins.bank.write(4 + pin * 8, 0);
        }
        Self { pins }
    }
}
impl mimop::state::RestoreState for IoQspi {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.pins.bank.pin_count() != 8 || self.pins.bank.base() != 0 {
            return Err(mimop::state::StateError::InvalidState("IO_QSPI".into()));
        }
        self.pins.bank.validate_restored()
    }
    fn rebuild_caches(&mut self) {
        self.pins.bank.rebuild_caches();
    }
}
