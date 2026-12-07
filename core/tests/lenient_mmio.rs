use essiun_core::lenient_mmio::{
    LenientMmio, LenientMmioWarning, MmioAccessDirection, MmioPolicy, MmioWriteKind,
};

const USB_BASE: u32 = 0x5011_0000;
const TBMAN_BASE: u32 = 0x4006_c000;
const RESET_VALUES: &[(u32, u32)] = &[(0x1000, 0x1122_3344), (0x2000, 0xaabb_ccdd)];

#[test]
fn policy_is_strict_by_default() {
    assert_eq!(MmioPolicy::default(), MmioPolicy::Strict);
}

#[test]
fn normal_writes_merge_only_the_selected_lanes() {
    let mut store = LenientMmio::default();
    assert_eq!(store.read(0x1000), 0);

    store.write(0x1000, 0x1122_3344, u32::MAX, MmioWriteKind::Normal);
    assert_eq!(store.read(0x1000), 0x1122_3344);

    store.write(0x1000, 0xaa00, 0xff00, MmioWriteKind::Normal);
    assert_eq!(store.read(0x1000), 0x1122_aa44);

    store.write(0x1000, 0xbbcc_0000, 0xffff_0000, MmioWriteKind::Normal);
    assert_eq!(store.read(0x1000), 0xbbcc_aa44);

    store.write(0x1000, 0x0000_005a, 0xff, MmioWriteKind::Normal);
    assert_eq!(store.read(0x1000), 0xbbcc_aa5a);
}

#[test]
fn atomic_writes_apply_only_to_the_selected_lanes_at_every_width() {
    for width in [1u32, 2, 4] {
        let (lane_mask, value) = match width {
            1 => (0x0000_ff00, 0x0000_a500),
            2 => (0xffff_0000, 0xa55a_0000),
            4 => (u32::MAX, 0xa55a_5aa5),
            _ => unreachable!(),
        };

        let initial = 0x1122_3344;
        let operand = value & lane_mask;
        let masked_initial = initial & lane_mask;

        for (kind, transformed) in [
            (MmioWriteKind::Normal, operand),
            (MmioWriteKind::Xor, masked_initial ^ operand),
            (MmioWriteKind::Set, masked_initial | operand),
            (MmioWriteKind::Clr, masked_initial & !operand),
        ] {
            let mut store = LenientMmio::default();
            store.write(0x2000, initial, u32::MAX, MmioWriteKind::Normal);
            store.write(0x2000, value, lane_mask, kind);
            assert_eq!(
                store.read(0x2000),
                (initial & !lane_mask) | (transformed & lane_mask),
                "kind={kind:?}, width={width}"
            );
        }
    }
}

#[test]
fn atomic_byte_and_halfword_writes_do_not_touch_neighbour_lanes() {
    let mut store = LenientMmio::default();
    store.write(0x3000, 0x1122_3344, u32::MAX, MmioWriteKind::Normal);

    store.write(0x3000, 0x0000_ff00, 0x0000_ff00, MmioWriteKind::Xor);
    assert_eq!(store.read(0x3000), 0x1122_cc44);

    store.write(0x3000, 0x00f0_0000, 0xffff_0000, MmioWriteKind::Set);
    assert_eq!(store.read(0x3000), 0x11f2_cc44);

    store.write(0x3000, 0x0000_000c, 0x0000_00ff, MmioWriteKind::Clr);
    assert_eq!(store.read(0x3000), 0x11f2_cc40);
}

#[test]
fn documented_reset_values_seed_reads_write_merges_and_resets() {
    let mut store = LenientMmio::with_reset_values(RESET_VALUES);
    assert_eq!(store.read(0x1000), 0x1122_3344);
    assert_eq!(store.read(0x2000), 0xaabb_ccdd);
    assert_eq!(store.read(0x3000), 0);

    store.write(0x1000, 0x0000_aa00, 0xff00, MmioWriteKind::Normal);
    assert_eq!(store.read(0x1000), 0x1122_aa44);
    store.write(0x2000, 0x0000_00ff, 0xff, MmioWriteKind::Set);
    assert_eq!(store.read(0x2000), 0xaabb_ccff);

    store.clear_values();
    assert_eq!(store.read(0x1000), 0x1122_3344);
    assert_eq!(store.read(0x2000), 0xaabb_ccdd);
    store.write(0x1000, 0, u32::MAX, MmioWriteKind::Normal);
    store.clear_all();
    assert_eq!(store.read(0x1000), 0x1122_3344);
}

#[test]
fn warnings_are_once_per_register_in_first_access_order() {
    let mut store = LenientMmio::default();
    store.record_access(
        "USBCTRL_REGS",
        USB_BASE,
        0x5011_0040,
        0x5011_2040,
        MmioAccessDirection::Write,
        4,
        17,
        0x2000_0100,
    );
    // The normal and atomic-alias addresses above denote the same stored word.
    store.record_access(
        "USBCTRL_REGS",
        USB_BASE,
        0x5011_0040,
        0x5011_0041,
        MmioAccessDirection::Read,
        1,
        18,
        0x2000_0100,
    );
    store.record_access(
        "USBCTRL_REGS",
        USB_BASE,
        0x5011_0004,
        0x5011_0005,
        MmioAccessDirection::Read,
        1,
        19,
        0x2000_0100,
    );
    store.record_access(
        "TBMAN",
        TBMAN_BASE,
        TBMAN_BASE,
        TBMAN_BASE,
        MmioAccessDirection::Read,
        2,
        20,
        0x2000_0100,
    );

    let warnings = store.warnings();
    assert_eq!(warnings.len(), 3);
    assert_eq!(warnings[0].block_name, "USBCTRL_REGS");
    assert_eq!(warnings[0].block_base, USB_BASE);
    assert_eq!(warnings[0].address, 0x5011_0040);
    assert_eq!(warnings[0].first_address, 0x5011_2040);
    assert_eq!(warnings[0].direction, MmioAccessDirection::Write);
    assert_eq!(warnings[0].width, 4);
    assert_eq!(warnings[0].first_tick, 17);
    assert_eq!(warnings[0].pc, 0x2000_0100);
    assert_eq!(warnings[1].address, 0x5011_0004);
    assert_eq!(warnings[1].first_tick, 19);
    assert_eq!(warnings[2].block_name, "TBMAN");
    assert_eq!(
        warnings[0].to_string(),
        "lenient MMIO: unmodelled register 0x50110040 in USBCTRL_REGS (0x50110000) treated as a plain register; first access: write32 at 0x50112040, tick 17, pc 0x20000100"
    );
    assert_eq!(
        store.warning_lines(),
        warnings.iter().map(ToString::to_string).collect::<Vec<_>>()
    );
}

#[test]
fn warning_display_includes_pc() {
    let warning = LenientMmioWarning {
        block_name: "TBMAN",
        block_base: TBMAN_BASE,
        address: TBMAN_BASE,
        first_address: TBMAN_BASE,
        direction: MmioAccessDirection::Read,
        width: 4,
        first_tick: 9,
        pc: 0x2000_0100,
    };
    assert_eq!(
        warning.to_string(),
        "lenient MMIO: unmodelled register 0x4006c000 in TBMAN (0x4006c000) treated as a plain register; first access: read32 at 0x4006c000, tick 9, pc 0x20000100"
    );
}

#[test]
fn clear_values_preserves_warning_history_and_clear_all_drops_it() {
    let mut store = LenientMmio::default();
    store.write(TBMAN_BASE, 0xdead_beef, u32::MAX, MmioWriteKind::Normal);
    store.record_access(
        "TBMAN",
        TBMAN_BASE,
        TBMAN_BASE,
        TBMAN_BASE,
        MmioAccessDirection::Write,
        4,
        3,
        0x2000_0100,
    );

    store.clear_values();
    assert_eq!(store.read(TBMAN_BASE), 0);
    assert_eq!(store.warnings().len(), 1);
    store.record_access(
        "TBMAN",
        TBMAN_BASE,
        TBMAN_BASE,
        TBMAN_BASE + 0x1000,
        MmioAccessDirection::Read,
        4,
        4,
        0x2000_0100,
    );
    assert_eq!(store.warnings().len(), 1);
    assert_eq!(store.warnings()[0].first_address, TBMAN_BASE);

    store.write(TBMAN_BASE, 1, u32::MAX, MmioWriteKind::Normal);
    store.clear_all();
    assert_eq!(store.read(TBMAN_BASE), 0);
    assert!(store.warnings().is_empty());
    store.record_access(
        "TBMAN",
        TBMAN_BASE,
        TBMAN_BASE + 8,
        TBMAN_BASE + 8,
        MmioAccessDirection::Read,
        1,
        5,
        0x2000_0100,
    );
    assert_eq!(store.warnings().len(), 1);
    assert_eq!(store.warnings()[0].first_address, TBMAN_BASE + 8);
}
