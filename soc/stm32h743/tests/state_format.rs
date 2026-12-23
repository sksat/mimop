use essiun_core::board::OpLimitPolicy;
use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_stm32h743::system::Stm32h743System;

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_stm32h743::state::STM32H743_STATE_SCHEMA_VERSION, 11);
    let bytes = Stm32h743System::new(None).save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "4885817e707fa12708d738478ff690c67b5c7de011950870ceaab53bc1efd69f",
        "Review schema compatibility and bump STM32H743_STATE_SCHEMA_VERSION for layout changes."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(essiun_stm32h743::state::STM32H743_STATE_SCHEMA_VERSION, 11);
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
        hash, "e9dfa9d09951fcf8d2a160d9b92991b68338db56726fc2f1acf88bf3e2e39117",
        "Review schema compatibility and bump STM32H743_STATE_SCHEMA_VERSION for layout changes."
    );
}

#[test]
fn rejects_schema_ten_before_decoding_payload() {
    use essiun_core::state::{StateError, StateMeta, encode_state};
    let bytes = encode_state(
        StateMeta {
            id: "essiun-stm32h743",
            variant: &[],
            schema_version: 10,
            firmware_fingerprint: None,
        },
        &(),
    )
    .unwrap();
    assert!(matches!(
        Stm32h743System::new(None).restore_state(&bytes),
        Err(StateError::SchemaMismatch {
            expected: 11,
            actual: 10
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

#[test]
fn rejects_other_part_atomically() {
    let mut a = Stm32h743System::new(None);
    let mut b = Stm32h743System::with_part(essiun_stm32h743::Part::H753, None);
    let first = a.save_state().unwrap();
    let second = b.save_state().unwrap();
    use essiun_core::state::{peek_state_header, variant_bytes};
    assert_eq!(
        peek_state_header(&second).unwrap().variant,
        variant_bytes(&essiun_stm32h743::Part::H753).unwrap()
    );
    let error = a.restore_state(&second).unwrap_err().to_string();
    assert!(error.contains("H743") && error.contains("H753"), "{error}");
    assert!(b.restore_state(&first).is_err());
    assert_eq!(a.save_state().unwrap(), first);
    assert_eq!(b.save_state().unwrap(), second);
    b.restore_state(&second).unwrap();
}

#[test]
fn h743_rejects_saved_irq_79_even_with_matching_part_metadata() {
    let mut invalid = Stm32h743System::new(None);
    invalid.scs_mut().nvic.configure_optional_irq(true);
    invalid.cpu_write32(0xe000ef00, 79).unwrap();
    let mut receiver = Stm32h743System::new(None);
    let before = receiver.save_state().unwrap();
    let err = receiver
        .restore_state(&invalid.save_state().unwrap())
        .unwrap_err();
    assert!(err.to_string().contains("NVIC"));
    assert_eq!(before, receiver.save_state().unwrap());
}
