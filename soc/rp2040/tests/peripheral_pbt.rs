//! Property-based tests for peripheral subsystems: NVIC priority selection, Timer.

use proptest::prelude::*;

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
                for irq in 0..32u8 {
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

// === ADC: conversion, FIFO and free-running properties ===

mod adc {
    use super::*;
    use essiun_core::time::Tick;
    use essiun_rp2040::adc::Adc;

    const TICKS_PER_CONV: u64 = 250; // 96 cycles @ 48MHz mapped to 125MHz ticks
    const VREF_MV: u32 = 3300;
    const MAX_CODE: u32 = 0xFFF;

    // CS / FCS bits used by the tests.
    const CS_EN: u32 = 1 << 0;
    const CS_START_ONCE: u32 = 1 << 2;
    const CS_START_MANY: u32 = 1 << 3;
    const CS_AINSEL_SHIFT: u32 = 12;
    const FCS_EN: u32 = 1 << 0;
    const FCS_LEVEL_SHIFT: u32 = 16;
    const FCS_LEVEL_MASK: u32 = 0xF << FCS_LEVEL_SHIFT;

    fn expected_code(mv: u32) -> u32 {
        let mv = mv.min(VREF_MV);
        ((mv as u64 * MAX_CODE as u64) / VREF_MV as u64) as u32
    }

    proptest! {
        /// Any injected voltage converts to the saturating linear code.
        #[test]
        fn voltage_converts_linearly(mv in 0u32..6000, ch in 0u8..4) {
            let mut adc = Adc::new();
            adc.set_channel_mv(ch as usize, mv);
            adc.write(Tick(0), 0x00, CS_EN | CS_START_ONCE | ((ch as u32) << CS_AINSEL_SHIFT));
            adc.step(Tick(TICKS_PER_CONV));
            prop_assert_eq!(adc.read(0x04), expected_code(mv));
        }

        /// Result is always within the 12-bit range, regardless of input.
        #[test]
        fn result_within_12bit(mv in 0u32..100_000, ch in 0u8..4) {
            let mut adc = Adc::new();
            adc.set_channel_mv(ch as usize, mv);
            adc.write(Tick(0), 0x00, CS_EN | CS_START_ONCE | ((ch as u32) << CS_AINSEL_SHIFT));
            adc.step(Tick(TICKS_PER_CONV));
            prop_assert!(adc.read(0x04) <= MAX_CODE);
        }

        /// A single conversion never completes before TICKS_PER_CONV.
        #[test]
        fn conversion_not_early(elapsed in 0u64..(TICKS_PER_CONV - 1)) {
            let mut adc = Adc::new();
            adc.set_channel_mv(0, 1650);
            adc.write(Tick(0), 0x00, CS_EN | CS_START_ONCE);
            adc.step(Tick(elapsed));
            // READY (CS bit 8) must still be low.
            prop_assert_eq!(adc.read(0x00) & (1 << 8), 0);
        }

        /// Free-running fills the FIFO by one entry per conversion interval,
        /// capped at the depth-4 watermark.
        #[test]
        fn free_running_fifo_level(n in 1u64..4) {
            let mut adc = Adc::new();
            adc.write(Tick(0), 0x08, FCS_EN);
            adc.set_channel_mv(0, 3300);
            adc.write(Tick(0), 0x00, CS_EN | CS_START_MANY);
            adc.step(Tick(n * TICKS_PER_CONV));
            let level = (adc.read(0x08) & FCS_LEVEL_MASK) >> FCS_LEVEL_SHIFT;
            prop_assert_eq!(level, n as u32);
        }

        /// FIFO pop returns values in push order (FIFO semantics).
        #[test]
        fn fifo_is_fifo_order(a in 0u32..4000, b in 0u32..4000) {
            let mut adc = Adc::new();
            adc.write(Tick(0), 0x08, FCS_EN);
            adc.set_channel_mv(0, a);
            adc.write(Tick(0), 0x00, CS_EN | CS_START_ONCE);
            adc.step(Tick(TICKS_PER_CONV));
            adc.set_channel_mv(0, b);
            adc.write(Tick(0), 0x00, CS_EN | CS_START_ONCE);
            adc.step(Tick(2 * TICKS_PER_CONV));
            prop_assert_eq!(adc.read(0x0C), expected_code(a));
            prop_assert_eq!(adc.read(0x0C), expected_code(b));
        }
    }
}

// === PWM: counter, wrap period, duty, and divider properties ===

mod pwm {
    use super::*;
    use essiun_core::time::Tick;
    use essiun_rp2040::pwm::Pwm;

    // Register offsets for slice 0.
    const CSR: u32 = 0x00;
    const DIV: u32 = 0x04;
    const CC: u32 = 0x0C;
    const TOP: u32 = 0x10;
    const INTR: u32 = 0xA4;
    const INTE: u32 = 0xA8;
    const CSR_EN: u32 = 1 << 0;

    /// Build an enabled, free-running slice-0 PWM with DIV=1.0.
    fn enabled_div1(top: u16) -> Pwm {
        let mut pwm = Pwm::new();
        pwm.write(TOP, top as u32);
        pwm.write(CSR, CSR_EN);
        pwm
    }

    proptest! {
        /// With DIV=1.0, a free-running slice wraps exactly every (TOP+1) ticks.
        #[test]
        fn wrap_period_is_top_plus_one(top in 1u16..2000, periods in 1u32..5) {
            let mut pwm = enabled_div1(top);
            pwm.write(INTE, 1);
            let mut wraps = 0u32;
            let total = (top as u32 + 1) * periods;
            for _ in 0..total {
                if pwm.step() {
                    wraps += 1;
                    pwm.write(INTR, 1); // clear so the next wrap re-asserts INTE-masked
                }
            }
            prop_assert_eq!(wraps, periods,
                "expected {} wraps over {} ticks (TOP={})", periods, total, top);
        }

        /// After N ticks (N <= TOP) at DIV=1.0, the counter equals N and the
        /// A output is high iff N < CC.A. Verifies the observed-output model.
        #[test]
        fn counter_and_duty_consistency(
            top in 16u16..1000,
            cc_a in 0u16..1000,
            steps in 0u16..1000,
        ) {
            prop_assume!(cc_a <= top);
            prop_assume!(steps <= top);
            let mut pwm = enabled_div1(top);
            pwm.write(CC, cc_a as u32);
            for _ in 0..steps {
                pwm.step();
            }
            prop_assert_eq!(pwm.counter(0), steps, "counter tracks tick count");
            // Output A is high while ctr < CC.A (no inversion).
            prop_assert_eq!(pwm.output_a(0), steps < cc_a,
                "A high iff ctr({}) < CC.A({})", steps, cc_a);
        }

        /// next_due predicts exactly the tick at which the counter advances by
        /// one: stepping that many ticks produces exactly one edge.
        #[test]
        fn next_due_predicts_first_edge(div_int in 1u32..32, top in 1u16..500) {
            let mut pwm = Pwm::new();
            pwm.write(TOP, top as u32);
            pwm.write(DIV, div_int << 4); // integer divider, FRAC=0
            pwm.write(CSR, CSR_EN);

            let start = pwm.counter(0);
            let due = pwm.next_due(Tick(0)).expect("running slice has next_due");
            let n = due.0;
            prop_assert_eq!(n, div_int as u64, "integer divider edge cadence");

            // Step (n-1) ticks: no edge yet.
            for _ in 0..(n - 1) {
                pwm.step();
            }
            prop_assert_eq!(pwm.counter(0), start, "no edge before next_due tick");
            // The n-th tick produces exactly one edge.
            pwm.step();
            prop_assert_eq!(pwm.counter(0), start.wrapping_add(1) % (top + 1),
                "exactly one counter edge at next_due tick");
        }

        /// Phase-correct mode produces a symmetric triangle: the counter never
        /// exceeds TOP and the wrap period is 2*TOP edges.
        #[test]
        fn phase_correct_period_is_twice_top(top in 2u16..500) {
            let mut pwm = Pwm::new();
            pwm.write(TOP, top as u32);
            pwm.write(INTE, 1);
            pwm.write(CSR, CSR_EN | (1 << 1)); // PH_CORRECT
            let mut wraps = 0u32;
            let total = (top as u32) * 2 * 2; // two full periods
            let mut max_ctr = 0u16;
            for _ in 0..total {
                if pwm.step() {
                    wraps += 1;
                    pwm.write(INTR, 1);
                }
                max_ctr = max_ctr.max(pwm.counter(0));
            }
            prop_assert_eq!(wraps, 2, "two wraps over two phase-correct periods");
            prop_assert!(max_ctr <= top, "counter never exceeds TOP in PH_CORRECT");
        }
    }
}
