use mimop_core::state::RestoreState;
use mimop_stm32_common::ip::dma_cselr::DmaCselr;

#[test]
fn seven_zero_based_channels_and_byte_lanes() {
    let mut mux = DmaCselr::default();
    assert_eq!(mux.selected(0), 0);
    mux.write(0xf7654321, u32::MAX);
    mux.write(0x0000a000, 0xff00);
    assert_eq!(mux.read(), 0x0765a021);
    assert_eq!(
        std::array::from_fn(|i| mux.selected(i)),
        [1, 2, 0, 10, 5, 6, 7]
    );
    let copy: DmaCselr = serde_json::from_str(&serde_json::to_string(&mux).unwrap()).unwrap();
    copy.validate_restored().unwrap();
    assert_eq!(copy.read(), mux.read());
    let bad: DmaCselr = serde_json::from_str("268435456").unwrap();
    assert!(bad.validate_restored().is_err());
}
