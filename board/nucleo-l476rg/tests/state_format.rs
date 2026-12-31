use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_l476rg::NucleoL476rg;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoL476rg::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-l476rg");
    assert_eq!(header.schema_version, 15);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "81a255ef103c19e5d7a8bfdd4f7f2dd8ce11a890cb57a36e5df365cbdb9a2a59",
        "payload layout changed; bump board schema before updating this hash"
    );
}
