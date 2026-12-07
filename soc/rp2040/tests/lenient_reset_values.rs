use essiun_rp2040::lenient_reset_values::RESET_VALUES;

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
    assert_eq!(reset_value(0x4003_4030), Some(0x0000_0300)); // UART0.UARTCR
    assert_eq!(reset_value(0x4006_c000), Some(0x0000_0005)); // TBMAN.PLATFORM
}
