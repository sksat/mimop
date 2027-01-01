use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_l476rg::NucleoL476rg;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoL476rg::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-l476rg");
    assert_eq!(header.schema_version, 20);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "791ec8ae7491bb4e056941de220ce1b5e6480d7704630aabfa18a6856eabdac2",
        "payload layout changed; bump board schema before updating this hash"
    );
}
