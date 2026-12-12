use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_stm32f103::system::Stm32f103System;

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 5);
    let bytes = Stm32f103System::new(None).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "6f28ec7b42da6ea6693b93eba5a697c35dacabcf8f198a359b96a449ddb0cd9c",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(essiun_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 5);
    let mut system = Stm32f103System::new(None);
    let mut flash = [0xff; 0x100];
    flash[..4].copy_from_slice(&0x2000_5000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.run_until(essiun_core::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "b351b0021120603c06de8213bd03f56328a5414c6f54b23e3aa43a544483948d",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[path = "../../stm32-mainline/tests/support/glue_state.rs"]
mod stm32_glue;
use essiun_stm32f103::sleep::SleepKind;
type System = Stm32f103System;

#[test]
fn glue_payload_hash() {
    assert_eq!(essiun_stm32f103::state::STM32F103_STATE_SCHEMA_VERSION, 5);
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
        hash, "8bcb5a17252a9ef13698bfe6feb7f8209bab8c6983b490fec25d4c3cc1892c39",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump STM32F103_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
