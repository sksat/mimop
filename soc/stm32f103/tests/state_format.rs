use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_stm32f103::system::Stm32f103System;

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 23);
    let bytes = Stm32f103System::new(None).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "39cf5dbab5a98e25851292f3226e7abf1b3cfa7b4ed99421029b118b4bad4779",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 23);
    let mut system = Stm32f103System::new(None);
    let mut flash = [0xff; 0x100];
    flash[..4].copy_from_slice(&0x2000_5000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.run_until(mimop::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "92085d0b6c37237d35cc68003c0c7eb07150f916f3ba89d9e72852f3a3cc5e8f",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[path = "../../stm32-common/tests/support/glue_state.rs"]
mod stm32_glue;
use mimop_stm32f103::sleep::SleepKind;
type System = Stm32f103System;

#[test]
fn glue_payload_hash() {
    assert_eq!(mimop_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 23);
    let mut system = Stm32f103System::new(None);
    stm32_glue::enter_hardfault(&mut system);
    system.cpu_write32(0xe000_e008, 5).unwrap();
    stm32_glue::sleep_in_nmi(&mut system);
    assert_eq!(system.snapshot().scs.actlr, 5);
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "41c10465e93cddfe8321b9a22ea702c05f67306fa18282074a8fcedb331d218f",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
