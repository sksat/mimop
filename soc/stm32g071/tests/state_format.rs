use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_stm32g071::system::Stm32g071System;

#[test]
fn wfi_header_and_payload_hash() {
    assert_eq!(mimop_stm32g071::state::STM32G071_STATE_SCHEMA_VERSION, 16);
    // None encodes as a single zero byte. A sleeping core also covers the enum discriminant.
    let mut sys = Stm32g071System::new(None);
    sys.bus_mut().load_flash(0, &[0x30, 0xbf]);
    sys.cpu_mut().pc = 0x0800_0000;
    sys.step_one();
    assert!(sys.is_sleeping());
    let bytes = sys.save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "mimop-stm32g071");
    assert_eq!(header.schema_version, 16);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "cc53b6f5a3b63da0e45976c7d6bf36f61c2298a56b48ece39242cd13e3c183b6",
        "payload layout changed; bump STM32G071_STATE_SCHEMA_VERSION before updating this hash"
    );
}
