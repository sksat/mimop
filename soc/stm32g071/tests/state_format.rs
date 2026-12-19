use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_stm32g071::system::Stm32g071System;

#[test]
fn default_header_and_payload_hash() {
    assert_eq!(essiun_stm32g071::state::STM32G071_STATE_SCHEMA_VERSION, 5);
    let bytes = Stm32g071System::new(None).save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "essiun-stm32g071");
    assert_eq!(header.schema_version, 5);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "ac1b5f5a32a2f1cb6d8cf787f033eeb9f57a265c804f95c93eaaea9523902399",
        "payload layout changed; bump STM32G071_STATE_SCHEMA_VERSION before updating this hash"
    );
}
