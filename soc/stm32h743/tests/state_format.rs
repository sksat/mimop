use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_stm32h743::system::Stm32h743System;

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_stm32h743::state::STM32H743_STATE_SCHEMA_VERSION, 4);
    let bytes = Stm32h743System::new(None).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "1e7495ea86341dd85af3bc56f282eacd8a30e47e56aa603805e51b696a5c7fce",
        "Review schema compatibility and bump STM32H743_STATE_SCHEMA_VERSION for layout changes."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(essiun_stm32h743::state::STM32H743_STATE_SCHEMA_VERSION, 4);
    let mut system = Stm32h743System::new(None);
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
        hash, "aef8cc74b7abb17e77ded842ee50d34862b1420392bb3de5a4cc704da353f6a2",
        "Review schema compatibility and bump STM32H743_STATE_SCHEMA_VERSION for layout changes."
    );
}

#[test]
fn rejects_schema_three_before_decoding_payload() {
    use essiun_core::state::{StateError, StateMeta, encode_state};
    let bytes = encode_state(
        StateMeta {
            id: "essiun-stm32h743",
            variant: &[],
            schema_version: 3,
            firmware_fingerprint: None,
        },
        &(),
    )
    .unwrap();
    assert!(matches!(
        Stm32h743System::new(None).restore_state(&bytes),
        Err(StateError::SchemaMismatch {
            expected: 4,
            actual: 3
        })
    ));
}
