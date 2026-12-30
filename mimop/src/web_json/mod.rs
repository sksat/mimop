mod boot_config;
mod bridge;
pub use bridge::{Emulator, RTT_POLL_INTERVAL, RttState, UartRxPushSummary, usb_state_json};
pub(crate) use bridge::{WebBoard, WebFirmwareFingerprint};

pub(crate) fn builtin(name: &str) -> Result<Box<dyn crate::BuiltinBoard>, crate::BuildError> {
    Emulator::create(name, &Default::default()).map(|board| board as Box<dyn crate::BuiltinBoard>)
}

#[cfg(all(test, feature = "cli"))]
pub(crate) use bridge::snapshot_all_json;
