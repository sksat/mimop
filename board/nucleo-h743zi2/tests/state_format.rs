use mimop_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_h743zi2::NucleoH743zi2System;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoH743zi2System::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-h743zi2");
    assert_eq!(header.schema_version, 14);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "c9dbc227a99f810f70c8b95f0ca70cbb722cf60881807d95ebb9c77268c9ed7b",
        "payload layout changed; bump board schema before updating this hash"
    );
}

#[test]
fn rejects_schema_thirteen_before_decoding_payload() {
    use mimop_core::state::{StateError, StateMeta, encode_state};
    let bytes = encode_state(
        StateMeta {
            id: "nucleo-h743zi2",
            variant: &[],
            schema_version: 13,
            firmware_fingerprint: None,
        },
        &(),
    )
    .unwrap();
    assert!(matches!(
        NucleoH743zi2System::new().restore_state(&bytes),
        Err(StateError::SchemaMismatch {
            expected: 14,
            actual: 13
        })
    ));
}

#[test]
fn rejects_other_part_atomically() {
    let mut a = NucleoH743zi2System::new();
    let mut b = mimop_nucleo_h743zi2::NucleoH753ziSystem::new();
    let first = a.save_state().unwrap();
    let second = b.save_state().unwrap();
    let header = peek_state_header(&second).unwrap();
    assert_eq!(header.id, "nucleo-h753zi");
    assert_eq!(header.schema_version, 14);
    assert!(matches!(
        a.restore_state(&second),
        Err(mimop_core::state::StateError::IdMismatch { .. })
    ));
    assert!(b.restore_state(&first).is_err());
    assert_eq!(a.save_state().unwrap(), first);
    assert_eq!(b.save_state().unwrap(), second);
    b.restore_state(&second).unwrap();
}
