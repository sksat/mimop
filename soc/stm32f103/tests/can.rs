//! RM0008 §24, RCC APB1 clock and reset registers.
use mimop::bus::BusAccessor;
use mimop_stm32f103::bus::Stm32f103Bus as Bus;
#[test]
fn gated_loopback() {
    let mut bus = Bus::new(None);
    let en = 0x4002101c;
    let rst = 0x40021010;
    let master = 0x40006400;
    let can = 0x40006400;
    assert_eq!(bus.read32(&(), can), Ok(0));
    let mask = 1 << 25;
    bus.write32(&(), en, mask).unwrap();
    assert_eq!(bus.read32(&(), can), Ok(0x10002));
    for (a, v) in [
        (master + 0x21c, 1),
        (master + 0x200, 0xe00),
        (can, 1),
        (can + 28, 0xc0000000),
        (can, 0),
        (can + 0x180, 1),
    ] {
        bus.write32(&(), a, v).unwrap();
    }
    bus.set_now(mimop::Tick(500));
    assert_eq!(bus.read32(&(), can + 8).unwrap() & 15, 3);
    assert_eq!(bus.read32(&(), can + 12), Ok(1));
    bus.write32(&(), rst, mask).unwrap();
    bus.write32(&(), rst, 0).unwrap();
    assert_eq!(bus.read32(&(), can + 12), Ok(0));
    bus.write32(&(), en, (1 << 25) | (1 << 23)).unwrap();
    assert!(bus.take_unsupported().unwrap().contains("share PMA"));
}

mod common;
use mimop::{Tick, state::SaveState};
use proptest::prelude::*;

// RM0008 §§24.5 and 24.7. A wire completion must interrupt a CPU batch.
proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn deadlines_and_restore(id in 0u32..2048, chunk in 1u64..700, mid in 40u64..150) {
        let mut reference = common::program(&[0xe7fe]);
        for (addr, value) in [
            (0x4002_101c, 1 << 25),
            (0x4000_6400, 1),
            (0x4000_641c, 0xc000_0000),
            (0x4000_661c, 1),
            (0x4000_6600, 0),
            (0x4000_6414, 3),
            (0x4000_6400, 0),
            (0x4000_6584, 8),
            (0x4000_6580, id << 21 | 1),
        ] {
            reference.cpu_write32(addr, value).unwrap();
        }
        let mut batch = reference.fork().unwrap();
        for _ in 0..mid {
            prop_assert!(reference.step_one());
        }
        let mut restored = reference.fork().unwrap();
        for _ in mid..700 {
            prop_assert!(reference.step_one());
        }
        while batch.current_tick() < Tick(700) {
            batch.run_until(Tick(700.min(batch.current_tick().0 + chunk)));
        }
        restored.run_until(Tick(700));
        prop_assert_eq!(reference.cpu_read32(0x4000_65b0), Ok(id << 21));
        for s in [&mut batch, &mut restored] {
            prop_assert_eq!(s.cpu_read32(0x4000_65b0), Ok(id << 21));
            prop_assert!(reference.save_state().unwrap() == s.save_state().unwrap());
        }
    }
}
