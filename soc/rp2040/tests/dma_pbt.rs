//! Property-based tests for DMA controller.

use proptest::prelude::*;

use mimop_rp2040::bus::WriteKind;
use mimop_rp2040::dma::{DmaController, TREQ_UNPACED};

/// Set up a DMA channel for unpaced transfer.
fn setup_channel(
    dma: &mut DmaController,
    ch: usize,
    count: u32,
    incr_read: bool,
    incr_write: bool,
) {
    let base = (ch as u32) * 0x40;
    dma.write_reg(base, 0x2000_0000, WriteKind::Normal); // read_addr
    dma.write_reg(base + 0x04, 0x2001_0000, WriteKind::Normal); // write_addr
    dma.write_reg(base + 0x08, count, WriteKind::Normal); // trans_count
    // CTRL_TRIG: EN=1, DATA_SIZE=2(word), INCR_READ, INCR_WRITE, TREQ=0x3F(unpaced)
    let ctrl = 0x01
        | (2u32 << 2)  // word
        | if incr_read { 1u32 << 4 } else { 0 }
        | if incr_write { 1u32 << 5 } else { 0 }
        | ((TREQ_UNPACED as u32) << 15);
    dma.write_reg(base + 0x0C, ctrl, WriteKind::Normal);
}

proptest! {
    #[test]
    fn step_transfers_at_most_one(count in 2u32..=100) {
        let mut dma = DmaController::new();
        setup_channel(&mut dma, 0, count, true, true);

        // Step once — should get exactly one transfer
        let transfer = dma.step(u64::MAX); // all DREQ asserted
        prop_assert!(transfer.is_some(), "Expected one transfer");

        // Channel is still busy, so TRANS_COUNT reads remaining
        prop_assert!(dma.has_active_channels(), "should still be active after 1 of {} transfers", count);
        let remaining = dma.read_reg(0x08);
        prop_assert_eq!(remaining, count - 1, "remaining should decrease by 1");
    }

    #[test]
    fn remaining_monotonically_decreases(count in 2u32..=20) {
        let mut dma = DmaController::new();
        setup_channel(&mut dma, 0, count, true, true);

        let mut prev_remaining = count;
        for i in 0..count {
            let transfer = dma.step(u64::MAX);
            prop_assert!(transfer.is_some());
            if i < count - 1 {
                // Still busy: TRANS_COUNT reads remaining
                let remaining = dma.read_reg(0x08);
                prop_assert!(remaining < prev_remaining,
                    "remaining {} should be < prev {}", remaining, prev_remaining);
                prev_remaining = remaining;
            }
        }
        // After all transfers, channel should not be active
        prop_assert!(!dma.has_active_channels(), "should be done after {} transfers", count);
    }

    #[test]
    fn incr_read_advances_address(count in 1u32..=10) {
        let mut dma = DmaController::new();
        setup_channel(&mut dma, 0, count, true, false); // incr_read=true, incr_write=false

        let initial_read = dma.read_reg(0x00);
        let initial_write = dma.read_reg(0x04);

        for i in 0..count {
            dma.step(u64::MAX);
            let read_addr = dma.read_reg(0x00);
            let write_addr = dma.read_reg(0x04);
            prop_assert_eq!(read_addr, initial_read + (i + 1) * 4,
                "read_addr should advance by data_size per transfer");
            prop_assert_eq!(write_addr, initial_write,
                "write_addr should not advance when incr_write=false");
        }
    }

    #[test]
    fn incr_write_advances_address(count in 1u32..=10) {
        let mut dma = DmaController::new();
        setup_channel(&mut dma, 0, count, false, true); // incr_read=false, incr_write=true

        let initial_read = dma.read_reg(0x00);
        let initial_write = dma.read_reg(0x04);

        for i in 0..count {
            dma.step(u64::MAX);
            let read_addr = dma.read_reg(0x00);
            let write_addr = dma.read_reg(0x04);
            prop_assert_eq!(read_addr, initial_read,
                "read_addr should not advance when incr_read=false");
            prop_assert_eq!(write_addr, initial_write + (i + 1) * 4,
                "write_addr should advance by data_size per transfer");
        }
    }

    #[test]
    fn lowest_channel_wins(ch_a in 0usize..11, ch_b_offset in 1usize..=11) {
        let ch_b = (ch_a + ch_b_offset) % 12;
        let (lo, hi) = if ch_a < ch_b { (ch_a, ch_b) } else { (ch_b, ch_a) };

        let mut dma = DmaController::new();
        setup_channel(&mut dma, lo, 2, true, true);
        setup_channel(&mut dma, hi, 2, true, true);

        // Step once — lowest channel should get the transfer
        let transfer = dma.step(u64::MAX);
        prop_assert!(transfer.is_some());

        // lo's remaining should be 1, hi's should still be 2
        let lo_remaining = dma.read_reg(lo as u32 * 0x40 + 0x08);
        let hi_remaining = dma.read_reg(hi as u32 * 0x40 + 0x08);
        prop_assert_eq!(lo_remaining, 1, "lowest channel should have transferred");
        prop_assert_eq!(hi_remaining, 2, "higher channel should not have transferred");
    }

    #[test]
    fn dreq_not_asserted_blocks_transfer(treq_sel in 0u8..=62) {
        let mut dma = DmaController::new();
        let base = 0u32;
        dma.write_reg(base, 0x2000_0000, WriteKind::Normal);
        dma.write_reg(base + 0x04, 0x2001_0000, WriteKind::Normal);
        dma.write_reg(base + 0x08, 5, WriteKind::Normal);
        let ctrl = 0x01 | (2u32 << 2) | (1u32 << 4) | (1u32 << 5) | ((treq_sel as u32) << 15);
        dma.write_reg(base + 0x0C, ctrl, WriteKind::Normal);

        // Step with DREQ not asserted (dreq_state=0)
        let transfer = dma.step(0);
        prop_assert!(transfer.is_none(), "transfer should be blocked when DREQ not asserted");

        // RP2040 §2.5.3. TREQ 59–62 use the internal timers, independent of FIFO levels.
        let transfer = dma.step(1u64 << treq_sel);
        prop_assert_eq!(transfer.is_some(), treq_sel < 59);
    }

    #[test]
    fn w1c_clears_only_target_bits(
        initial_intr in any::<u16>(),
        clear_mask in any::<u16>(),
    ) {
        let mut dma = DmaController::new();
        // Manually force INTR bits by completing channels with IRQ
        // Instead, use INTF0 to set forced bits and verify INTS0
        dma.write_reg(0x408, initial_intr as u32, WriteKind::Normal); // INTF0
        dma.write_reg(0x404, 0xFFFF, WriteKind::Normal); // INTE0 = all enabled

        let ints_before = dma.ints0();
        prop_assert_eq!(ints_before, initial_intr as u32,
            "INTS0 should reflect INTF0 when INTE0 is all-ones");

        // W1C on INTR — should only clear INTR bits, not INTF0
        dma.write_reg(0x400, clear_mask as u32, WriteKind::Normal);
        let ints_after = dma.ints0();
        // INTF0 still has initial_intr, INTR now has initial&!clear_mask filtered through channels
        // Since we only set INTF0 (not INTR), clearing INTR shouldn't change INTS0
        prop_assert_eq!(ints_after, initial_intr as u32,
            "INTS0 should be unchanged because INTF0 still set");
    }

    #[test]
    fn ints_formula(
        intf_bits in 0u16..=0xFFF,
        inte_bits in 0u16..=0xFFF,
    ) {
        let mut dma = DmaController::new();
        // We can't directly set INTR, but we can set INTF0 and INTE0
        dma.write_reg(0x408, intf_bits as u32, WriteKind::Normal); // INTF0
        dma.write_reg(0x404, inte_bits as u32, WriteKind::Normal); // INTE0
        // INTR is 0 (no completions), so INTS0 = (0 | INTF0) & INTE0
        let expected = (intf_bits & inte_bits) as u32;
        prop_assert_eq!(dma.ints0(), expected,
            "INTS0 = (INTR | INTF0) & INTE0; INTF0={:#X}, INTE0={:#X}",
            intf_bits, inte_bits);
    }
}
