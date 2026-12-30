mod boot_config;
mod bridge;
pub use bridge::WebBoard;
pub use bridge::{Emulator, RTT_POLL_INTERVAL, RttState, UartRxPushSummary, usb_state_json};

pub(crate) fn builtin(name: &str) -> Result<Box<dyn crate::BuiltinBoard>, crate::BuildError> {
    Emulator::create(name, &Default::default())
}

pub use boot_config::WebBootRom;
#[cfg(all(test, feature = "cli"))]
pub(crate) use bridge::snapshot_all_json;
