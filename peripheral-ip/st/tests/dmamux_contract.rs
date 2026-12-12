use essiun_st_ip::dmamux::{Dmamux, reg};
#[test]
fn selection_reset_masks_and_unsupported() {
    let mut m = Dmamux::<7, 4>::new();
    assert_eq!(m.read(0), 0);
    assert_eq!(m.selected_request(0), None);
    assert_eq!(Dmamux::<7, 4>::writable_mask(0), 0x1fff_03ff);
    assert_eq!(m.write(0, 42, u32::MAX), None);
    assert_eq!(m.selected_request(0), Some(42));
    assert_eq!(
        m.write(4, 1 << 16, u32::MAX),
        Some("DMAMUX synchronization")
    );
    assert_eq!(
        m.write(8, 1 << 9, u32::MAX),
        Some("DMAMUX event generation")
    );
    assert_eq!(
        m.write(reg::RG_BASE, 1 << 16, u32::MAX),
        Some("DMAMUX request generator")
    );
    assert_eq!(m.read(reg::CSR), 0);
    assert_eq!(m.read(reg::RGSR), 0);
}
