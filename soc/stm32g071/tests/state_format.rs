use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_stm32g071::system::Stm32g071System;

#[test]
fn default_header_and_payload_hash() {
    assert_eq!(essiun_stm32g071::state::STM32G071_STATE_SCHEMA_VERSION, 1);
    let bytes = Stm32g071System::new(None).save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "essiun-stm32g071");
    assert_eq!(header.schema_version, 1);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "c66fb288a98eb68cf26b0e40f8d2d6ce5b6f549a52ad0c1a1799368f241a21c4",
        "payload layout changed; bump STM32G071_STATE_SCHEMA_VERSION before updating this hash"
    );
}
