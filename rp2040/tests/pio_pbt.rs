//! Property-based tests for PIO subsystem: instruction decoder, FIFO, execution engine.

use proptest::prelude::*;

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
