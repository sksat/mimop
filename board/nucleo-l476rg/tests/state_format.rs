use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_l476rg::NucleoL476rg;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoL476rg::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-l476rg");
    assert_eq!(header.schema_version, 12);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "7bfae1933b87a995f04a99ceed500f91d291377739bd0a9f42ab5df095ae8296",
        "payload layout changed; bump board schema before updating this hash"
    );
}
