use mimop_stm32f4::{chip::F4Chip, f411::Stm32f411};
const RESET_VALUES: &[(u32, u32)] = Stm32f411::RESET_VALUES;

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
    assert_eq!(reset_value(0x4000_5420), None);
    assert_eq!(reset_value(0x4001_3010), None);
    for (address, expected) in [
        (0x5000_0010, 0x8000_0000), // OTG_FS_GLOBAL.FS_GRSTCTL (RM0383)
        (0x4000_3008, 0x0000_0fff), // IWDG.RLR
    ] {
        assert_eq!(reset_value(address), Some(expected), "{address:#010x}");
    }
}
