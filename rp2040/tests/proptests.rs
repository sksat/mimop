//! Property-based tests for RP2040 subsystems.

use proptest::prelude::*;

// === Decoder: any u16 should produce a valid DecodedInsn or Undefined ===

mod decoder {
    use super::*;
    use essiun_rp2040::cpu::decode::{DecodedInsn, decode, is_32bit_prefix};

    proptest! {
        #[test]
        fn any_u16_decodes_without_panic(hw in any::<u16>()) {
            if !is_32bit_prefix(hw) {
                let result = decode(hw, None);
                prop_assert!(result.is_ok(), "16-bit decode should always succeed: {:?}", result);
            }
        }

        #[test]
        fn any_32bit_decodes_without_panic(hw1 in 0xE800u16..=0xFFFFu16, hw2 in any::<u16>()) {
            if is_32bit_prefix(hw1) {
                let result = decode(hw1, Some(hw2));
                prop_assert!(result.is_ok(), "32-bit decode should always succeed: {:?}", result);
            }
        }

        #[test]
        fn instruction_width_is_valid(hw in any::<u16>()) {
            if !is_32bit_prefix(hw) {
                let insn = decode(hw, None).unwrap();
                let w = insn.width();
                prop_assert!(w == 2 || w == 4, "width must be 2 or 4, got {}", w);
                // 16-bit instructions should have width 2
                match insn {
                    DecodedInsn::Bl { .. } | DecodedInsn::Mrs { .. } | DecodedInsn::Msr { .. }
                    | DecodedInsn::Dmb | DecodedInsn::Dsb | DecodedInsn::Isb => {
                        // These are 32-bit, shouldn't appear from 16-bit decode
                        prop_assert!(false, "32-bit insn from 16-bit decode");
                    }
                    _ => prop_assert_eq!(w, 2),
                }
            }
        }
    }
}

// === HW Divider: quotient * divisor + remainder == dividend ===

mod hw_divider {
    use super::*;
    use essiun_rp2040::sio::Sio;

    proptest! {
        #[test]
        fn unsigned_div_identity(dividend in any::<u32>(), divisor in 1u32..=u32::MAX) {
            let mut sio = Sio::new();
            sio.write(0x060, dividend);
            sio.write(0x064, divisor);
            let q = sio.read(0, 0x070);
            let r = sio.read(0, 0x074);
            prop_assert_eq!(
                q.wrapping_mul(divisor).wrapping_add(r),
                dividend,
                "dividend={}, divisor={}, q={}, r={}", dividend, divisor, q, r
            );
            // remainder < divisor
            prop_assert!(r < divisor, "remainder {} >= divisor {}", r, divisor);
        }

        #[test]
        fn signed_div_identity(dividend in any::<i32>(), divisor in prop::num::i32::ANY.prop_filter("non-zero", |&d| d != 0)) {
            let mut sio = Sio::new();
            sio.write(0x068, dividend as u32);
            sio.write(0x06C, divisor as u32);
            let q = sio.read(0, 0x070) as i32;
            let r = sio.read(0, 0x074) as i32;
            // Skip i32::MIN / -1 which wraps in Rust
            if !(dividend == i32::MIN && divisor == -1) {
                prop_assert_eq!(
                    q.wrapping_mul(divisor).wrapping_add(r),
                    dividend,
                    "dividend={}, divisor={}, q={}, r={}", dividend, divisor, q, r
                );
            }
        }

        #[test]
        fn unsigned_div_by_zero(dividend in any::<u32>()) {
            let mut sio = Sio::new();
            sio.write(0x060, dividend);
            sio.write(0x064, 0);
            prop_assert_eq!(sio.read(0, 0x070), 0xFFFFFFFF);
            prop_assert_eq!(sio.read(0, 0x074), dividend);
        }

        #[test]
        fn csr_ready_always_set(dividend in any::<u32>(), divisor in any::<u32>()) {
            let mut sio = Sio::new();
            sio.write(0x060, dividend);
            sio.write(0x064, divisor);
            let csr = sio.read(0, 0x078);
            prop_assert_eq!(csr & 1, 1, "READY bit must always be 1");
        }
    }
}

// === NVIC: priority selection properties ===

mod nvic_priority {
    use super::*;
    use essiun_rp2040::nvic::Nvic;

    proptest! {
        #[test]
        fn highest_pending_is_enabled_and_pending(
            enabled in any::<u32>(),
            pending in any::<u32>(),
        ) {
            let mut nvic = Nvic::new();
            nvic.write_reg(0xE000E100, enabled);
            nvic.write_reg(0xE000E200, pending);

            if let Some((irq, _prio)) = nvic.highest_pending_irq(false, 256) {
                let mask = 1u32 << irq;
                let actual_enabled = nvic.read_reg(0xE000E100).unwrap();
                let actual_pending = nvic.read_reg(0xE000E200).unwrap();
                prop_assert!(actual_enabled & mask != 0, "IRQ {} not enabled", irq);
                prop_assert!(actual_pending & mask != 0, "IRQ {} not pending", irq);
            }
        }

        #[test]
        fn primask_blocks_all(
            enabled in any::<u32>(),
            pending in any::<u32>(),
        ) {
            let mut nvic = Nvic::new();
            nvic.write_reg(0xE000E100, enabled);
            nvic.write_reg(0xE000E200, pending);
            prop_assert_eq!(nvic.highest_pending_irq(true, 256), None);
        }

        #[test]
        fn no_false_positives_when_none_enabled(pending in any::<u32>()) {
            let mut nvic = Nvic::new();
            // Don't enable any IRQs
            nvic.write_reg(0xE000E200, pending);
            prop_assert_eq!(nvic.highest_pending_irq(false, 256), None);
        }

        #[test]
        fn winner_has_lowest_priority_value(
            enabled in any::<u32>(),
            pending in any::<u32>(),
            prio_reg0 in any::<u32>(),
            prio_reg1 in any::<u32>(),
        ) {
            let mut nvic = Nvic::new();
            nvic.write_reg(0xE000E100, enabled);
            nvic.write_reg(0xE000E200, pending);
            nvic.write_reg(0xE000E400, prio_reg0);
            nvic.write_reg(0xE000E404, prio_reg1);

            if let Some((winner_irq, winner_prio)) = nvic.highest_pending_irq(false, 256) {
                // Verify no other actionable IRQ has strictly lower priority value
                let actual_enabled = nvic.read_reg(0xE000E100).unwrap();
                let actual_pending = nvic.read_reg(0xE000E200).unwrap();
                for irq in 0..26u8 {
                    let mask = 1u32 << irq;
                    if actual_enabled & mask != 0 && actual_pending & mask != 0 {
                        let prio = nvic.irq_priority(irq);
                        if prio < winner_prio {
                            prop_assert!(false,
                                "IRQ {} has priority {} < winner IRQ {} priority {}",
                                irq, prio, winner_irq, winner_prio);
                        }
                        if prio == winner_prio {
                            // Lower IRQ number should win
                            prop_assert!(irq >= winner_irq,
                                "IRQ {} has same priority {} as winner {} but lower number",
                                irq, prio, winner_irq);
                        }
                    }
                }
            }
        }
    }
}

// === Bus routing: addresses map to correct memory regions ===

// === Timer: next_due / step consistency ===

mod timer {
    use super::*;
    use essiun_core::time::Tick;
    use essiun_rp2040::timer::Timer;

    const TICKS_PER_US: u64 = 125;

    fn tick_at_us(us: u64) -> Tick {
        Tick(us * TICKS_PER_US)
    }

    proptest! {
        #[test]
        fn armed_alarm_has_next_due(target_us in 1u32..1_000_000) {
            let mut timer = Timer::new();
            timer.write(Tick(0), 0x38, 0x01); // INTE alarm0
            timer.write(Tick(0), 0x10, target_us); // ALARM0 (auto-arms)
            let due = timer.next_due(Tick(0));
            prop_assert!(due.is_some(), "armed alarm should have next_due");
        }

        #[test]
        fn no_armed_no_next_due(tick_val in 0u64..1_000_000) {
            let timer = Timer::new();
            prop_assert_eq!(timer.next_due(Tick(tick_val * TICKS_PER_US)), None);
        }

        #[test]
        fn step_at_due_fires(target_us in 1u32..100_000) {
            let mut timer = Timer::new();
            timer.write(Tick(0), 0x38, 0x01); // INTE alarm0
            timer.write(Tick(0), 0x10, target_us); // ALARM0

            // Step at the target time — alarm should fire
            let fired = timer.step(tick_at_us(target_us as u64));
            prop_assert_ne!(fired, 0, "alarm should fire at target_us={}", target_us);
        }

        #[test]
        fn step_before_due_does_not_fire(target_us in 2u32..100_000) {
            let mut timer = Timer::new();
            timer.write(Tick(0), 0x38, 0x01); // INTE alarm0
            timer.write(Tick(0), 0x10, target_us); // ALARM0

            // Step 1us before target — should not fire
            let fired = timer.step(tick_at_us((target_us - 1) as u64));
            prop_assert_eq!(fired, 0, "alarm should not fire before target_us={}", target_us);
        }

        #[test]
        fn fired_alarm_disarms(target_us in 1u32..100_000) {
            let mut timer = Timer::new();
            timer.write(Tick(0), 0x38, 0x01);
            timer.write(Tick(0), 0x10, target_us);

            timer.step(tick_at_us(target_us as u64));
            // After firing, next_due should be None (only 1 alarm was set)
            prop_assert_eq!(timer.next_due(tick_at_us(target_us as u64)), None,
                "fired alarm should be disarmed");
        }
    }
}

// === PIO instruction decoder: roundtrip and no-panic ===

mod pio_decoder {
    use super::*;
    use essiun_rp2040::pio::instruction::{SideSetConfig, decode, encode};

    proptest! {
        #[test]
        fn any_u16_decodes_without_panic(raw in any::<u16>()) {
            // With no side-set, decode should never panic (may return None for reserved fields).
            let _ = decode(raw, SideSetConfig::none());
        }

        #[test]
        fn any_u16_any_sideset_decodes_without_panic(
            raw in any::<u16>(),
            ss_count in 0u8..=5,
            optional in any::<bool>(),
        ) {
            // Ensure total_bits <= 5
            let config = if optional && ss_count >= 5 {
                SideSetConfig { count: 4, optional: true }
            } else {
                SideSetConfig { count: ss_count, optional }
            };
            if config.total_bits() <= 5 {
                let _ = decode(raw, config);
            }
        }

        #[test]
        fn roundtrip_encode_decode(raw in any::<u16>()) {
            let config = SideSetConfig::none();
            if let Some(instr) = decode(raw, config) {
                let re_encoded = encode(&instr, config);
                let re_decoded = decode(re_encoded, config);
                prop_assert_eq!(
                    re_decoded.as_ref(), Some(&instr),
                    "Full roundtrip mismatch: raw=0x{:04X}, re_encoded=0x{:04X}",
                    raw, re_encoded
                );
            }
        }

        #[test]
        fn roundtrip_with_sideset(
            raw in any::<u16>(),
            ss_count in 1u8..=4,
        ) {
            let config = SideSetConfig { count: ss_count, optional: false };
            if let Some(instr) = decode(raw, config) {
                let re_encoded = encode(&instr, config);
                let re_decoded = decode(re_encoded, config);
                prop_assert_eq!(
                    re_decoded.as_ref(), Some(&instr),
                    "Full roundtrip mismatch (sideset_count={}) raw=0x{:04X}",
                    ss_count, raw
                );
            }
        }
    }
}

// === PIO FIFO invariants ===

mod pio_fifo {
    use super::*;
    use essiun_rp2040::pio::execute::PioFifo;

    // Action enum for FIFO sequence testing
    #[derive(Debug, Clone)]
    enum FifoAction {
        TxPush(u32),
        TxPop,
        RxPush(u32),
        RxPop,
    }

    fn arb_fifo_action() -> impl Strategy<Value = FifoAction> {
        prop_oneof![
            any::<u32>().prop_map(FifoAction::TxPush),
            Just(FifoAction::TxPop),
            any::<u32>().prop_map(FifoAction::RxPush),
            Just(FifoAction::RxPop),
        ]
    }

    proptest! {
        #[test]
        fn fifo_level_invariant(actions in prop::collection::vec(arb_fifo_action(), 0..50)) {
            let mut fifo = PioFifo::new();
            for action in &actions {
                match action {
                    FifoAction::TxPush(v) => { fifo.tx_push(*v); }
                    FifoAction::TxPop => { fifo.tx_pop(); }
                    FifoAction::RxPush(v) => { fifo.rx_push(*v); }
                    FifoAction::RxPop => { fifo.rx_pop(); }
                }
                // Level never exceeds depth
                prop_assert!(fifo.tx_level() <= fifo.tx_depth_config(),
                    "TX level {} > depth {}", fifo.tx_level(), fifo.tx_depth_config());
                prop_assert!(fifo.rx_level() <= fifo.rx_depth_config(),
                    "RX level {} > depth {}", fifo.rx_level(), fifo.rx_depth_config());
                // Consistency: empty iff level==0, full iff level==depth
                prop_assert_eq!(fifo.tx_empty(), fifo.tx_level() == 0);
                prop_assert_eq!(fifo.tx_full(), fifo.tx_level() == fifo.tx_depth_config());
                prop_assert_eq!(fifo.rx_empty(), fifo.rx_level() == 0);
                prop_assert_eq!(fifo.rx_full(), fifo.rx_level() == fifo.rx_depth_config());
            }
        }

        #[test]
        fn fifo_ordering(values in prop::collection::vec(any::<u32>(), 1..=4)) {
            let mut fifo = PioFifo::new();
            // Push all values to TX
            for &v in &values {
                prop_assert!(fifo.tx_push(v), "TX push should succeed for {} items", values.len());
            }
            // Pop and verify FIFO order
            for &expected in &values {
                let popped = fifo.tx_pop();
                prop_assert_eq!(popped, Some(expected), "TX FIFO ordering violated");
            }
            prop_assert_eq!(fifo.tx_pop(), None, "TX should be empty after popping all");
        }

        #[test]
        fn fifo_rx_ordering(values in prop::collection::vec(any::<u32>(), 1..=4)) {
            let mut fifo = PioFifo::new();
            for &v in &values {
                prop_assert!(fifo.rx_push(v), "RX push should succeed");
            }
            for &expected in &values {
                let popped = fifo.rx_pop();
                prop_assert_eq!(popped, Some(expected), "RX FIFO ordering violated");
            }
        }

        #[test]
        fn fifo_push_full_returns_false(extra in any::<u32>()) {
            let mut fifo = PioFifo::new();
            // Fill TX to capacity (4)
            for i in 0..4u32 {
                prop_assert!(fifo.tx_push(i));
            }
            // 5th push should fail
            prop_assert!(!fifo.tx_push(extra), "Push to full TX should return false");
            // Existing data should be intact
            prop_assert_eq!(fifo.tx_pop(), Some(0));
        }

        #[test]
        fn fifo_join_tx_doubles_depth(values in prop::collection::vec(any::<u32>(), 5..=8)) {
            let mut fifo = PioFifo::new();
            fifo.set_join(true, false); // join TX: 8-entry TX, 0-entry RX
            prop_assert_eq!(fifo.tx_depth_config(), 8);
            // All pushes up to 8 should succeed
            for (i, &v) in values.iter().enumerate() {
                prop_assert!(fifo.tx_push(v),
                    "TX push #{} should succeed with joined depth 8", i);
            }
            prop_assert_eq!(fifo.tx_level(), values.len(),
                "TX level should match number of pushed values");
            // Verify data integrity: pop all and check FIFO order
            for &expected in &values {
                prop_assert_eq!(fifo.tx_pop(), Some(expected),
                    "Joined TX FIFO ordering violated");
            }
        }
    }
}

// === PIO instruction execution invariants ===

mod pio_execute {
    use super::*;
    use essiun_rp2040::pio::execute::{
        ExecResult, GpioPending, PioFifo, SmConfig, SmState, execute_instruction,
    };
    use essiun_rp2040::pio::instruction::{SideSetConfig, decode};

    fn arb_sm_state() -> impl Strategy<Value = SmState> {
        (
            0u8..=31,      // pc
            any::<u32>(),  // x
            any::<u32>(),  // y
            any::<u32>(),  // isr
            any::<u32>(),  // osr
            0u8..=32,      // isr_shift_count
            0u8..=32,      // osr_shift_count
            any::<bool>(), // osr_loaded
        )
            .prop_map(
                |(pc, x, y, isr, osr, isr_shift_count, osr_shift_count, osr_loaded)| SmState {
                    pc,
                    x,
                    y,
                    isr,
                    osr,
                    isr_shift_count,
                    osr_shift_count,
                    osr_loaded,
                    delay_remaining: 0,
                    enabled: true,
                    stall: None,
                },
            )
    }

    fn arb_sm_config() -> impl Strategy<Value = SmConfig> {
        (
            // Group 1: wrap/threshold/shift config (10 elements)
            (
                0u8..=31,      // wrap_top
                0u8..=31,      // wrap_bottom
                0u8..=32,      // push_threshold
                0u8..=32,      // pull_threshold
                any::<bool>(), // autopush
                any::<bool>(), // autopull
                any::<bool>(), // in_shift_right
                any::<bool>(), // out_shift_right
            ),
            // Group 2: pin config (6 elements)
            (
                0u8..=29, // set_base
                0u8..=5,  // set_count
                0u8..=29, // out_base
                0u8..=32, // out_count
                0u8..=29, // in_base
                0u8..=29, // jmp_pin
            ),
        )
            .prop_map(
                |(
                    (
                        wrap_top,
                        wrap_bottom,
                        push_threshold,
                        pull_threshold,
                        autopush,
                        autopull,
                        in_shift_right,
                        out_shift_right,
                    ),
                    (set_base, set_count, out_base, out_count, in_base, jmp_pin),
                )| {
                    SmConfig {
                        side_set: SideSetConfig::none(),
                        side_set_pindirs: false,
                        wrap_top,
                        wrap_bottom,
                        push_threshold,
                        pull_threshold,
                        autopush,
                        autopull,
                        in_shift_right,
                        out_shift_right,
                        set_base,
                        set_count,
                        out_base,
                        out_count,
                        in_base,
                        sideset_base: 0,
                        jmp_pin,
                        status_sel_rx: false,
                        status_n: 0,
                    }
                },
            )
    }

    proptest! {
        #[test]
        fn execute_never_panics(
            raw in any::<u16>(),
            sm_state in arb_sm_state(),
            config in arb_sm_config(),
            gpio_in in any::<u32>(),
        ) {
            if let Some(instr) = decode(raw, SideSetConfig::none()) {
                let mut sm = sm_state;
                let mut fifo = PioFifo::new();
                let mut irq_flags = 0u8;
                let mut gpio = GpioPending::new();
                let _ = execute_instruction(
                    &mut sm, &config, &instr, &mut fifo,
                    &mut irq_flags, &mut gpio, gpio_in, 0,
                );
            }
        }

        #[test]
        fn pc_always_in_range(
            raw in any::<u16>(),
            sm_state in arb_sm_state(),
            config in arb_sm_config(),
            gpio_in in any::<u32>(),
        ) {
            if let Some(instr) = decode(raw, SideSetConfig::none()) {
                let mut sm = sm_state;
                let mut fifo = PioFifo::new();
                let mut irq_flags = 0u8;
                let mut gpio = GpioPending::new();
                let _ = execute_instruction(
                    &mut sm, &config, &instr, &mut fifo,
                    &mut irq_flags, &mut gpio, gpio_in, 0,
                );
                prop_assert!(sm.pc <= 31, "PC {} out of range after executing 0x{:04X}", sm.pc, raw);
            }
        }

        #[test]
        fn shift_counts_in_range(
            raw in any::<u16>(),
            sm_state in arb_sm_state(),
            config in arb_sm_config(),
            gpio_in in any::<u32>(),
        ) {
            if let Some(instr) = decode(raw, SideSetConfig::none()) {
                let mut sm = sm_state;
                let mut fifo = PioFifo::new();
                let mut irq_flags = 0u8;
                let mut gpio = GpioPending::new();
                let _ = execute_instruction(
                    &mut sm, &config, &instr, &mut fifo,
                    &mut irq_flags, &mut gpio, gpio_in, 0,
                );
                prop_assert!(sm.isr_shift_count <= 32,
                    "ISR shift count {} > 32", sm.isr_shift_count);
                prop_assert!(sm.osr_shift_count <= 32,
                    "OSR shift count {} > 32", sm.osr_shift_count);
            }
        }

        #[test]
        fn stall_is_idempotent(
            raw in any::<u16>(),
            sm_state in arb_sm_state(),
            config in arb_sm_config(),
            gpio_in in any::<u32>(),
        ) {
            if let Some(instr) = decode(raw, SideSetConfig::none()) {
                let mut sm = sm_state;
                let mut fifo = PioFifo::new();
                let mut irq_flags = 0u8;
                let mut gpio = GpioPending::new();
                let result = execute_instruction(
                    &mut sm, &config, &instr, &mut fifo,
                    &mut irq_flags, &mut gpio, gpio_in, 0,
                );
                if let ExecResult::Stall(_) = result {
                    // Capture state after first stall
                    let sm_snapshot = sm.clone();
                    let fifo_tx = fifo.tx_level();
                    let fifo_rx = fifo.rx_level();

                    // Execute same instruction again — should stall again with same state
                    let mut gpio2 = GpioPending::new();
                    let result2 = execute_instruction(
                        &mut sm, &config, &instr, &mut fifo,
                        &mut irq_flags, &mut gpio2, gpio_in, 0,
                    );
                    prop_assert!(matches!(result2, ExecResult::Stall(_)),
                        "Second execution should also stall");
                    prop_assert_eq!(sm.pc, sm_snapshot.pc, "PC changed during stall retry");
                    prop_assert_eq!(sm.x, sm_snapshot.x, "X changed during stall retry");
                    prop_assert_eq!(sm.y, sm_snapshot.y, "Y changed during stall retry");
                    prop_assert_eq!(fifo.tx_level(), fifo_tx, "TX level changed during stall");
                    prop_assert_eq!(fifo.rx_level(), fifo_rx, "RX level changed during stall");
                }
            }
        }
    }
}

// === DMA controller invariants ===

mod dma_controller {
    use super::*;
    use essiun_core::bus::WriteKind;
    use essiun_rp2040::dma::{DmaController, TREQ_UNPACED};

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

            // Step with only our DREQ asserted
            let transfer = dma.step(1u64 << treq_sel);
            prop_assert!(transfer.is_some(), "transfer should proceed when DREQ asserted");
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
}

mod bus_routing {
    use super::*;
    use essiun_core::bus::BusAccessor;
    use essiun_rp2040::bus::{MasterId, SimpleBus};

    proptest! {
        #[test]
        fn rom_addresses_readable(offset in 0u32..16384) {
            let mut bus = SimpleBus::new();
            bus.rom_mut().load(offset, &[0x42]);
            let result = bus.read8(&MasterId::Cpu0, offset);
            prop_assert_eq!(result.unwrap(), 0x42);
        }

        #[test]
        fn rom_addresses_not_writable(offset in 0u32..16384) {
            let mut bus = SimpleBus::new();
            let result = bus.write8(&MasterId::Cpu0, offset, 0x42);
            prop_assert!(result.is_err());
        }

        #[test]
        fn sram_roundtrip(offset in 0u32..264*1024-3) {
            let addr = 0x20000000 + (offset & !3); // word-aligned
            let mut bus = SimpleBus::new();
            let val = 0xDEADBEEF_u32;
            bus.write32(&MasterId::Cpu0, addr, val).unwrap();
            let result = bus.read32(&MasterId::Cpu0, addr).unwrap();
            prop_assert_eq!(result, val);
        }

        #[test]
        fn unmapped_addresses_fail(addr in prop::sample::select(vec![
            0x30000000u32, 0x40000000, 0x50000000, 0x80000000, 0xA0000000, 0xC0000000,
        ])) {
            let mut bus = SimpleBus::new();
            let result = bus.read8(&MasterId::Cpu0, addr);
            prop_assert!(result.is_err(), "address 0x{:08X} should be unmapped", addr);
        }

        #[test]
        fn sram_byte_access(offset in 0u32..264*1024, value in any::<u8>()) {
            let addr = 0x20000000 + offset;
            let mut bus = SimpleBus::new();
            bus.write8(&MasterId::Cpu0, addr, value).unwrap();
            let result = bus.read8(&MasterId::Cpu0, addr).unwrap();
            prop_assert_eq!(result, value);
        }

        #[test]
        fn alignment_enforced(offset in 0u32..264*1024) {
            let addr = 0x20000000 + offset;
            let mut bus = SimpleBus::new();
            if addr % 4 != 0 {
                let result = bus.read32(&MasterId::Cpu0, addr);
                prop_assert!(result.is_err(), "unaligned word read at 0x{:08X} should fail", addr);
            }
            if addr % 2 != 0 {
                let result = bus.read16(&MasterId::Cpu0, addr);
                prop_assert!(result.is_err(), "unaligned halfword read at 0x{:08X} should fail", addr);
            }
        }
    }
}
