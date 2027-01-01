use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_stm32f103::system::Stm32f103System;

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 21);
    let bytes = Stm32f103System::new(None).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "245512e13d5e10117c11c704ac31b100847bd6a9df36f6cb9f17095c9f5363f1",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 21);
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
        hash, "73a6d71bfd64cd02dfcf7e84e06082c0a2530797aafd11a3c269c320e4121233",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[path = "../../stm32-common/tests/support/glue_state.rs"]
mod stm32_glue;
use mimop_stm32f103::sleep::SleepKind;
type System = Stm32f103System;

#[test]
fn glue_payload_hash() {
    assert_eq!(mimop_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 21);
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
        hash, "5b5b81e4ca52a287d18b77f6c7d0f1755c2e62de86dbb502a7adce762651de7a",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
