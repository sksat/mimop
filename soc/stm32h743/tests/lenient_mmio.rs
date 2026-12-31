mod common;
use common::*;
use mimop::lenient_mmio::{LenientMmio, LenientPolicy};
use mimop_stm32h743::{
    lenient_policy::Stm32Policy, lenient_reset_values::RESET_VALUES, silicon_map::*,
};
#[test]
fn strict_and_lenient() {
    let mut b = bus();
    let p = Stm32Policy::new();
    let mut m = LenientMmio::with_reset_values(RESET_VALUES);
    assert_eq!(p.read(&mut m, 0x5100800c, 4, 0, 0), Some(0));
    for a in [
        0x40017400, 0x58000418, 0x58026400, 0x40028bfc, 0x40028dfc, 0x400293fc,
    ] {
        assert!(b.read32(&(), a).is_err());
        assert!(unmodelled_silicon(a));
        assert!(p.write(&mut m, a, 4, 123, 0, 0));
        assert_eq!(p.read(&mut m, a, 4, 1, 0), Some(123));
    }
    for a in [
        0x40002400,
        0x42000000,
        0x40028001,
        0x40028b00,
        0x40028d00,
        0x40029000,
        0x40028e00,
        0x52000000,
        0x52009000,
        0x40007400,
        0x48023000,
        0x58027000,
        0x40020000,
        0x40020400,
        0x40020800,
        0x40022000,
        0x40022100,
        0x40022308,
        0x58026000,
        0x58026308,
        0x58025400,
        0x58025800,
        0x58000c00,
        0x58004000,
        0x58004050,
        0x52004000,
        0x22000000,
        R,
        R + 0x70,
        R + 0x74,
        0x58000404,
        0x51008108,
        0x58000420,
        0x40000000,
        0x58000000,
        0x58000408,
        P,
        U,
        F,
        F + 4,
        F + 8,
        F + 0x104,
        F + 0x110,
        0x08000000,
        0x08100000,
        0x1ff00000,
    ] {
        assert!(!p.claims(a));
    }
    assert!(unmodelled_silicon(0x1ff00000));
    assert!(!unmodelled_silicon(0x42000000));
}

#[test]
fn named_strict_diagnostics_and_reset_lanes() {
    let p = Stm32Policy::new();
    let mut m = LenientMmio::with_reset_values(RESET_VALUES);
    let hrtim = 0x40017414;
    assert_eq!(p.read(&mut m, hrtim, 4, 0, 0), Some(0xffff));
    assert!(p.write(&mut m, hrtim + 1, 1, 0xab, 1, 0));
    assert_eq!(p.read(&mut m, hrtim, 4, 2, 0), Some(0xabff));
    assert!(!p.claims(0x40003808));
    assert!(!p.claims(0x40005418));
    for (a, name) in [
        (0x58000418, "SYSCFG"),
        (0x1ff00000, "System memory"),
        (0x58004000, "RTC"),
    ] {
        assert!(unmodelled_reason(a).unwrap().contains(name));
    }
}
#[test]
fn firmware_spi2_access() {
    use mimop::board::MmioPolicy;
    let mut s = common::program(&[0x6008, 0x680a]);
    s.cpu_mut().r[1] = 0x40003800;
    s.cpu_mut().r[0] = 42;
    let mut lenient = s.fork().unwrap();
    assert!(s.step_one() && s.step_one());
    assert_eq!(s.cpu().r[2], 0);
    lenient.set_mmio_policy(MmioPolicy::Lenient);
    assert!(lenient.step_one() && lenient.step_one());
    assert_eq!(lenient.cpu().r[2], 0);
    assert_eq!(lenient.lenient_mmio_warnings().len(), 0);
}

#[test]
fn mdma_hardware_requests_halt_in_both_modes() {
    use mimop::board::MmioPolicy;
    for mode in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut s = program(&[0x7008]);
        s.set_mmio_policy(mode);
        s.cpu_write32(R + 0xd4, 1).unwrap();
        s.cpu_mut().r[0] = 1;
        s.cpu_mut().r[1] = 0x5200040c;
        assert!(!s.step_one());
        let msg = s.halt_reason().unwrap();
        assert!(
            msg.contains("MDMA channel 15") && msg.contains("TSEL"),
            "{msg}"
        );
    }
}

#[test]
fn gpv_hole_halts_in_strict_mode() {
    for offset in [0x800c, 0x18108] {
        let mut s = program(&[0x680a]);
        s.cpu_mut().r[1] = 0x5100_0000 + offset;
        assert!(!s.step_one());
        assert!(
            s.halt_reason()
                .unwrap()
                .contains(&format!("unmodelled silicon AXI+0x{offset:x}"))
        );
    }
}

#[test]
fn lenient_batch_equivalence() {
    use mimop::{board::MmioPolicy, state::SaveState, time::Tick};
    for mpu in [false, true] {
        let mut stepped = program(&[
            0x6018, 0x681a, // Round-trip through SRAM before the first retry.
            0x600a, 0x684c, // Write DMA, then read a different word for warning order.
            0x680a, 0x2a2a, 0xd1fc, // Poll the written word for 42.
            0xbf30, 0x2501, 0xe7fe, // WFI, mark wakeup, spin.
        ]);
        stepped.set_mmio_policy(MmioPolicy::Lenient);
        stepped.cpu_mut().r[..4].copy_from_slice(&[42, 0x40029040, 0, 0x24000000]);
        if mpu {
            stepped.cpu_write32(0xe000_ed94, 5).unwrap();
        }
        stepped.cpu_write32(0xe000_e014, 99).unwrap();
        stepped.cpu_write32(0xe000_e010, 7).unwrap();
        let mut batched = stepped.fork().unwrap();
        for limit in [32, 87, 150] {
            while stepped.current_tick() < Tick(limit) {
                assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
            }
            batched.run_until(Tick(limit));
            assert_eq!(batched.halt_reason(), stepped.halt_reason());
            assert_eq!(batched.current_tick(), stepped.current_tick());
            assert_eq!(
                batched.executed_instructions(),
                stepped.executed_instructions()
            );
            assert_eq!(stepped.lenient_mmio_warning_count(), 2);
            assert_eq!(
                batched.lenient_mmio_warnings(),
                stepped.lenient_mmio_warnings()
            );
            assert!(
                batched.save_state().unwrap() == stepped.save_state().unwrap(),
                "MPU {mpu}, tick {limit}"
            );
            assert_eq!(batched.is_sleeping(), limit < 100);
        }
        assert_eq!(batched.cpu().r[5], 1);
        assert!(batched.batched_ticks() > 0);
        assert!(batched.sleep_ff_ticks() > 0);
    }
}

#[test]
fn lenient_batch_pending_host_request() {
    use mimop::{board::MmioPolicy, state::SaveState, time::Tick};
    let mut stepped = program(&[0x3001, 0xe7fd]);
    stepped.set_mmio_policy(MmioPolicy::Lenient);
    let mut batched = stepped.fork().unwrap();
    for s in [&mut stepped, &mut batched] {
        s.cpu_write32(0xe000_ef90, 0).unwrap();
        assert!(s.scs().has_control_request());
    }
    assert!(!stepped.step_one());
    batched.run_until(Tick(64));
    assert_eq!(batched.halt_reason(), stepped.halt_reason());
    assert_eq!(batched.current_tick(), stepped.current_tick());
    assert_eq!(
        batched.executed_instructions(),
        stepped.executed_instructions()
    );
    assert!(batched.save_state().unwrap() == stepped.save_state().unwrap());
}

#[test]
fn h753_crypto_access_diagnostics_and_restore() {
    use mimop::{board::MmioPolicy, state::SaveState};
    use mimop_stm32h743::{Part, system::Stm32h743System};
    for (address, reset) in [(0x48021004, 3), (0x48021018, 1)] {
        let mut strict = program_on(Stm32h743System::with_part(Part::H753, None), &[0x680a]);
        strict.cpu_mut().r[1] = address;
        let mut lenient = strict.fork().unwrap();
        strict.cpu_write32(R + 0xdc, 16).unwrap();
        assert!(strict.step_one());
        assert_eq!(strict.cpu().r[2], reset);
        lenient.cpu_write32(R + 0xdc, 16).unwrap();
        lenient.set_mmio_policy(MmioPolicy::Lenient);
        assert!(lenient.step_one());
        assert_eq!(lenient.cpu().r[2], reset);
        assert!(lenient.lenient_mmio_warnings().is_empty());
        lenient.cpu_write32(address, 42).unwrap();
        strict
            .restore_state(&lenient.save_state().unwrap())
            .unwrap();
        assert_eq!(strict.cpu_read32(address), Ok(reset));
    }
}

#[test]
fn h753_crypto_holes_keep_their_block_names_in_both_policies() {
    use mimop::board::MmioPolicy;
    use mimop_stm32h743::{Part, system::Stm32h743System};
    for (address, name) in [(0x4802_13fc, "CRYP"), (0x4802_17fc, "HASH")] {
        for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
            let mut s = program_on(Stm32h743System::with_part(Part::H753, None), &[0x680a]);
            s.set_mmio_policy(policy);
            s.cpu_mut().r[1] = address;
            assert!(!s.step_one());
            assert!(s.halt_reason().unwrap().contains(name));
            assert!(s.lenient_mmio_warnings().is_empty());
        }
    }
}
