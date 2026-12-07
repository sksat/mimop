use essiun_stm32f411::lenient_reset_values::RESET_VALUES;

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
    for (address, expected) in [
        (0x5000_0010, 0x8000_0000), // OTG_FS_GLOBAL.FS_GRSTCTL (RM0383)
        (0x4000_3008, 0x0000_0fff), // IWDG.RLR
        (0x4000_5420, 0x0000_0002), // I2C1.TRISE, derived from I2C3
        (0x4001_3010, 0x0000_0007), // SPI1.CRCPR, derived from I2S2ext
    ] {
        assert_eq!(reset_value(address), Some(expected), "{address:#010x}");
    }
}
