use essiun_core::board::OpLimitPolicy;
use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_stm32h743::system::Stm32h743System;

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_stm32h743::state::STM32H743_STATE_SCHEMA_VERSION, 9);
    let bytes = Stm32h743System::new(None).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "6e795bd576d3d82c68886b40a9c8400e3e6389e4f5432d9c97ad6a28f0e113b5",
        "Review schema compatibility and bump STM32H743_STATE_SCHEMA_VERSION for layout changes."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(essiun_stm32h743::state::STM32H743_STATE_SCHEMA_VERSION, 9);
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
        hash, "46543d48e15944b43446454e4631a903e309ab8833dac193e9b104739deb1bd6",
        "Review schema compatibility and bump STM32H743_STATE_SCHEMA_VERSION for layout changes."
    );
}

#[test]
fn rejects_schema_eight_before_decoding_payload() {
    use essiun_core::state::{StateError, StateMeta, encode_state};
    let bytes = encode_state(
        StateMeta {
            id: "essiun-stm32h743",
            variant: &[],
            schema_version: 8,
            firmware_fingerprint: None,
        },
        &(),
    )
    .unwrap();
    assert!(matches!(
        Stm32h743System::new(None).restore_state(&bytes),
        Err(StateError::SchemaMismatch {
            expected: 9,
            actual: 8
        })
    ));
}

#[test]
fn operating_limit_policy_and_warnings_round_trip() {
    let mut system = Stm32h743System::new(None);
    system
        .bus_mut()
        .load_flash(0, &0x2000_5000u32.to_le_bytes());
    system
        .bus_mut()
        .load_flash(4, &0x0800_0041u32.to_le_bytes());
    system.bus_mut().load_flash(0x40, &0xe7feu16.to_le_bytes());
    system.reset().unwrap();
    system.set_op_limit_policy(OpLimitPolicy::Warn);
    system.cpu_write32(0x5200_2000, 0x20).unwrap();
    system.cpu_write32(0x5200_2000, 0).unwrap();
    system.step_one();
    assert!(!system.is_halted(), "{:?}", system.halt_reason());
    assert_eq!(system.op_limit_warnings().len(), 1);
    let bytes = system.save_state().unwrap();
    let mut restored = Stm32h743System::new(None);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.op_limit_policy(), OpLimitPolicy::Warn);
    assert_eq!(restored.op_limit_warnings(), system.op_limit_warnings());
}
