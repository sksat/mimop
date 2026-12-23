use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_stm32g071::system::Stm32g071System;

#[test]
fn default_header_and_payload_hash() {
    assert_eq!(essiun_stm32g071::state::STM32G071_STATE_SCHEMA_VERSION, 6);
    let bytes = Stm32g071System::new(None).save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "essiun-stm32g071");
    assert_eq!(header.schema_version, 6);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "d502ae24e4e7e6500d63266f27d048fde7bdc69c9ba9428df45d90e96374b9bb",
        "payload layout changed; bump STM32G071_STATE_SCHEMA_VERSION before updating this hash"
    );
}
