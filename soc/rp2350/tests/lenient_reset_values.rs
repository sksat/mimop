use essiun_rp2350::lenient_reset_values::RESET_VALUES;

fn reset_value(address: u32) -> Option<u32> {
    RESET_VALUES
        .binary_search_by_key(&address, |(address, _)| *address)
        .ok()
        .map(|index| RESET_VALUES[index].1)
}

#[test]
fn table_is_sorted_duplicate_free_and_nonzero() {
    assert!(RESET_VALUES.iter().all(|(_, value)| *value != 0));
    assert!(RESET_VALUES.windows(2).all(|pair| pair[0].0 < pair[1].0));
}

#[test]
fn documented_reset_value_spot_checks() {
    assert_eq!(reset_value(0x4016_0000), Some(0x0000_0001)); // TBMAN.PLATFORM
    assert_eq!(reset_value(0x5011_0040), Some(0x0000_0004)); // USB_MAIN_CTRL
    assert_eq!(reset_value(0x5011_004c), Some(0x0000_8000)); // USB_SIE_CTRL
}
