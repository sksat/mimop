//! STM32L4 channel request selection (RM0351 Rev 9, DMA_CSELR).
use mimop_core::state::{RestoreState, StateError};

pub const OFFSET: u32 = 0xa8;
const MASK: u32 = 0x0fff_ffff;

#[derive(Default, Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct DmaCselr(u32);
impl DmaCselr {
    pub const fn new() -> Self {
        Self(0)
    }
    pub fn valid_saved_state(&self) -> bool {
        self.0 & !MASK == 0
    }

    pub fn read(&self) -> u32 {
        self.0 & MASK
    }
    pub fn write(&mut self, value: u32, lanes: u32) {
        self.0 = crate::ip::merge(self.0, value, lanes, MASK);
    }
    /// Zero-based channel index, as in ChannelDma. Request zero is a real selection.
    pub fn selected(&self, channel: usize) -> u8 {
        assert!(channel < 7);
        ((self.0 >> (channel * 4)) & 15) as u8
    }
}
impl RestoreState for DmaCselr {
    fn validate_restored(&self) -> Result<(), StateError> {
        if !self.valid_saved_state() {
            return Err(StateError::InvalidState("DMA_CSELR reserved bits".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
