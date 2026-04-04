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
