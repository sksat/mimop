mod boot_config;
mod bridge;
pub mod can;
mod pin_functions;
pub use bridge::WebBoard;
pub use bridge::{Emulator, RTT_POLL_INTERVAL, RttState, UartRxPushSummary, usb_state_json};

/// Constructors for all built-in project board selectors.
pub fn board_registry() -> mimop::BoardRegistry {
    let mut registry = mimop::BoardRegistry::new();
    for id in [
        "nrf52840-dk",
        "xiao-nrf52840",
        "xiao-ch32x035",
        "pico",
        "pico2",
        "xiao-rp2040",
        "xiao-rp2350",
        "arduino-uno",
        "nucleo-f411re",
        "nucleo-f446re",
        "nucleo-g071rb",
        "nucleo-l476rg",
        "nucleo-h743zi2",
        "nucleo-h753zi",
        "blue-pill",
    ] {
        registry.register_boxed(id, move || Ok(Emulator::create(id, &Default::default())?));
    }
    registry
}
pub use boot_config::WebBootRom;
#[cfg(all(test, feature = "cli"))]
pub(crate) use bridge::snapshot_all_json;
pub use pin_functions::{pin_functions, selected_pin_functions};
