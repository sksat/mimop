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
