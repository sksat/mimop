use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_nucleo_g071rb::NucleoG071rbSystem;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rbSystem::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 4);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "d1906130a374c5fdb0d326d4827ff8d3a90173e4db753381c24fd1be65e4269f",
        "payload layout changed; bump board schema before updating this hash"
    );
}
