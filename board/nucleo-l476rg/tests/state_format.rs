use mimop_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_l476rg::NucleoL476rgSystem;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoL476rgSystem::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-l476rg");
    assert_eq!(header.schema_version, 5);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "2344ba576efe6c67cabc652429d7517bd1df021f4e3e94d621089b48f0357fb6",
        "payload layout changed; bump board schema before updating this hash"
    );
}
