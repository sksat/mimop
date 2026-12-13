mod common;
#[test]
fn last_word_and_unimplemented_lanes() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(0xe000_e004), Ok(4));
    s.cpu_write32(0xe000_e110, 0xffe00000).unwrap();
    assert_eq!(s.cpu_read32(0xe000_e110), Ok(1 << 21));
    s.cpu_write32(0xe000_e494, 0xffffff00).unwrap();
    assert_eq!(s.cpu_read32(0xe000_e494), Ok(0xf000));
    s.cpu_write32(0xe000_e190, !0).unwrap();
    assert_eq!(s.cpu_read32(0xe000_e110), Ok(0));
    assert_eq!(s.snapshot().scs.nvic_priority.len(), 150);
}

#[test]
fn wakeup_vector_is_deliverable_but_padding_is_inert() {
    let mut s = common::program(&[0xe7fe]);
    s.bus_mut()
        .load_flash(165 * 4, &0x08000201u32.to_le_bytes());
    s.cpu_write32(0xe000e110, !0).unwrap();
    s.cpu_write32(0xe000e210, 0xffe00000).unwrap();
    assert_eq!(s.cpu_read32(0xe000e210), Ok(1 << 21));
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 165);
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 0);
}
