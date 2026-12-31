//! Property-based tests for PIO subsystem: instruction decoder, FIFO, execution engine.

use proptest::prelude::*;

mod block_oracle {
    use super::*;
    use mimop::time::Tick;
    use mimop_rp2040::pio::block::PioBlock;
    use mimop_rp2040::pio::instruction::SideSetConfig;

    fn word() -> impl Strategy<Value = u16> {
        prop_oneof![
            // SET to every destination (PINS, X, Y, PINDIRS and the reserved ones).
            5 => (0u16..=0x1fff).prop_map(|v| 0xe000 | v),
            2 => Just(0x80a0), // PULL block
            1 => any::<u16>(),
            1 => 0u16..=0x1fff, // JMP
            1 => (0u16..=0x1fff).prop_map(|v| 0x2000 | v), // WAIT
            1 => (0u16..=0x1fff).prop_map(|v| 0x4000 | v), // IN
            1 => (0u16..=0x1fff).prop_map(|v| 0x6000 | v), // OUT
            1 => (0u16..=0x1fff).prop_map(|v| 0xa000 | v), // MOV
            1 => (0u16..=0x1fff).prop_map(|v| 0xc000 | v), // IRQ
        ]
    }

    fn state(block: &PioBlock) -> String {
        format!(
            "{:?} {:?} {:?} {} {} {} {} {} {:?}",
            block.sm,
            block.fifo,
            block.clkdiv,
            block.fdebug,
            block.irq_flags,
            block.gpio_out(),
            block.gpio_oe(),
            block.last_gpio_in(),
            block.next_due()
        )
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]
        #[test]
        fn step_matches_generic(
            program in prop::collection::vec(word(), 32),
            config in prop::collection::vec(prop_oneof![3 => any::<u8>(), 1 => 28u8..32], 28),
            fifo_data in prop::collection::vec(any::<u32>(), 4),
            inputs in prop::collection::vec(any::<u32>(), 64),
        ) {
            let mut fast = PioBlock::new();
            fast.instr_mem.copy_from_slice(&program);
            for i in 0..4 {
                let c = &config[i * 7..i * 7 + 7];
                let sm = &mut fast.sm_config[i];
                let ss_count = c[0] % 6;
                let optional = c[1] & 1 != 0 && ss_count < 5;
                sm.side_set = SideSetConfig { count: ss_count, optional };
                sm.side_set_pindirs = c[1] & 2 != 0;
                sm.wrap_bottom = c[2] & 31;
                sm.wrap_top = c[3] & 31;
                sm.set_base = c[4] & 31;
                sm.set_count = c[5] % 6;
                sm.out_base = c[6] & 31;
                sm.out_count = c[4] % 33;
                sm.in_base = c[5] & 31;
                sm.sideset_base = c[6] & 31;
                sm.jmp_pin = c[4] & 31;
                sm.in_shift_right = c[1] & 4 != 0;
                sm.out_shift_right = c[1] & 8 != 0;
                sm.autopush = c[1] & 16 != 0;
                sm.autopull = c[1] & 32 != 0;
                sm.push_threshold = c[2] % 33;
                sm.pull_threshold = c[3] % 33;
                fast.clkdiv[i].int = 1 + (c[0] % 3) as u16;
                fast.clkdiv[i].frac = c[1];
                if c[2] & 1 != 0 { fast.fifo[i].tx_push(fifo_data[i]); }
            }
            // Single-SM blocks (the fast path) in about half of the cases.
            let enabled = if config[0] & 0x80 != 0 {
                1 << (config[0] & 3)
            } else {
                1 | ((config[0] as u32) & 0xe)
            };
            let t = enabled.trailing_zeros() as usize;
            let mut reference = PioBlock::new();
            reference.instr_mem = fast.instr_mem;
            reference.sm = fast.sm.clone();
            reference.sm_config = fast.sm_config.clone();
            reference.fifo = fast.fifo.clone();
            reference.clkdiv = fast.clkdiv.clone();
            fast.set_ctrl(enabled, Tick(0));
            reference.set_ctrl(enabled, Tick(0));
            for n in 0..256 {
                if n == 64 {
                    fast.instr_mem[fast.sm[t].pc as usize] = 0xe001;
                    reference.instr_mem[reference.sm[t].pc as usize] = 0xe001;
                }
                if n == 128 {
                    fast.sm_config[t].side_set = SideSetConfig::none();
                    reference.sm_config[t].side_set = SideSetConfig::none();
                }
                if n == 32 || n == 224 {
                    // Flip only SIDE_EN: same count, same instruction words.
                    let side_set = &mut fast.sm_config[t].side_set;
                    if side_set.count < 5 {
                        side_set.optional = !side_set.optional;
                    }
                    reference.sm_config[t].side_set = *side_set;
                }
                if n % 50 == 49 {
                    // Host clears the sticky FDEBUG bits (W1C register write).
                    fast.fdebug = 0;
                    reference.fdebug = 0;
                }
                if n == 192 {
                    fast.fifo[t].tx_push(fifo_data[t]);
                    reference.fifo[t].tx_push(fifo_data[t]);
                }
                if n == 96 || n == 160 {
                    fast.clkdiv[t].int = 1 + (n / 96) as u16;
                    reference.clkdiv[t].int = fast.clkdiv[t].int;
                    fast.clkdiv[t].frac = config[t * 7 + 1].wrapping_add(n as u8);
                    reference.clkdiv[t].frac = fast.clkdiv[t].frac;
                }
                let due = fast.next_due().unwrap();
                prop_assert!(fast.is_due(due));
                prop_assert!(!fast.is_due(Tick(due.0.wrapping_add(1))));
                let gpio_in = inputs[n % inputs.len()];
                fast.step(due, gpio_in);
                reference.step_reference(due, gpio_in);
                prop_assert_eq!(state(&fast), state(&reference), "tick {}", n);
            }
        }
    }

    #[test]
    fn set_and_empty_pull_retry_match_generic() {
        for (word, side_set) in [
            (0xe001, SideSetConfig::none()),
            (0xe025, SideSetConfig::none()),
            (0xe047, SideSetConfig::none()),
            (0xe080, SideSetConfig::none()),
            (0xe09f, SideSetConfig::none()),
            (0x80a0, SideSetConfig::none()),
            (0xe301, SideSetConfig::none()),
            (0xe201, SideSetConfig::none()),
            (0xe007, SideSetConfig::none()),
            (
                0xf001,
                SideSetConfig {
                    count: 1,
                    optional: false,
                },
            ),
            (
                0xf001,
                SideSetConfig {
                    count: 1,
                    optional: true,
                },
            ),
        ] {
            for i in 0..4 {
                let mut fast = PioBlock::new();
                fast.instr_mem[0] = word;
                fast.sm_config[i].wrap_top = 0;
                fast.sm_config[i].side_set = side_set;
                if word == 0xe007 {
                    fast.sm_config[i].set_base = 30;
                    fast.sm_config[i].set_count = 3;
                }
                fast.set_ctrl(1 << i, Tick(0));
                let mut reference = PioBlock::new();
                reference.instr_mem[0] = word;
                reference.sm_config[i].wrap_top = 0;
                reference.sm_config[i].side_set = side_set;
                if word == 0xe007 {
                    reference.sm_config[i].set_base = 30;
                    reference.sm_config[i].set_count = 3;
                }
                reference.set_ctrl(1 << i, Tick(0));
                for _ in 0..128 {
                    let due = fast.next_due().unwrap();
                    fast.step(due, 0x1234_5678);
                    reference.step_reference(due, 0x1234_5678);
                    assert_eq!(state(&fast), state(&reference), "word {word:#06x}, SM{i}");
                }
            }
        }
    }
}

// === PIO instruction decoder: roundtrip and no-panic ===

mod pio_decoder {
    use super::*;
    use mimop_rp2040::pio::instruction::{SideSetConfig, decode, encode};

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
    use mimop_rp2040::pio::execute::PioFifo;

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
    use mimop_rp2040::pio::execute::{
        ExecResult, GpioPending, PioFifo, SmConfig, SmState, execute_instruction,
    };
    use mimop_rp2040::pio::instruction::{SideSetConfig, decode};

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
                |(pc, x, y, isr, osr, isr_shift_count, osr_shift_count, osr_loaded)| {
                    let mut sm = SmState::new();
                    sm.pc = pc;
                    sm.x = x;
                    sm.y = y;
                    sm.isr = isr;
                    sm.osr = osr;
                    sm.isr_shift_count = isr_shift_count;
                    sm.osr_shift_count = osr_shift_count;
                    sm.osr_loaded = osr_loaded;
                    sm.enabled = true;
                    sm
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
