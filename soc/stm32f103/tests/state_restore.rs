mod common;

use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32f103::system::Stm32f103System;

#[test]
fn continue_mid_sleep() {
    let mut s = common::program(&[0xbf30, 0x3001, 0xe7fc]);
    s.cpu_write32(0xe000_e014, 31).unwrap();
    s.cpu_write32(0xe000_e010, 7).unwrap();
    s.run_until(Tick(21));
    assert!(s.is_sleeping());
    let mut decoded = Stm32f103System::new(None);
    decoded.restore_state(&s.save_state().unwrap()).unwrap();
    let mut copies = [
        decoded,
        s.fork().unwrap(),
        Stm32f103System::from_state(s.to_state().unwrap()).unwrap(),
    ];
    for t in [32, 33, 1000] {
        s.run_until(Tick(t));
        for copy in &mut copies {
            copy.run_until(Tick(t));
            assert_eq!(copy.snapshot(), s.snapshot());
            assert_eq!(copy.save_state().unwrap(), s.save_state().unwrap());
        }
    }
    assert!(s.cpu().r[0] > 0);
}

#[test]
fn pending_gpio_lock_survives_restore() {
    use essiun_stm32f103::memory_map::{GPIOA_BASE, RCC_BASE};
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x18, 1 << 2).unwrap();
    let lock = GPIOA_BASE + 0x18;
    s.cpu_write32(lock, 2).unwrap();
    s.cpu_write32(lock, 0x10001).unwrap();
    let mut restored = Stm32f103System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    restored.cpu_write32(lock, 1).unwrap();
    restored.cpu_write32(lock, 0x10001).unwrap();
    assert_eq!(restored.cpu_read32(lock), Ok(1));
    assert_eq!(restored.cpu_read32(lock), Ok(0x10001));
}

#[test]
fn pwr_retains_configuration_while_gated() {
    use essiun_stm32f103::memory_map::{PWR_BASE, RCC_BASE};
    let mut s = common::program(&[0xe7fe]);
    let enable = RCC_BASE + 0x1c;
    s.cpu_write32(enable, 1 << 28).unwrap();
    // RM0008 §5.4: CWUF/CSBF are commands. WUF/SBF/PVDO are read-only.
    s.cpu_write32(PWR_BASE, !0).unwrap();
    s.cpu_write32(PWR_BASE + 4, !0).unwrap();
    s.cpu_write32(enable, 0).unwrap();
    s.cpu_write32(PWR_BASE, 0).unwrap();
    assert_eq!(s.cpu_read32(PWR_BASE), Ok(0));
    let mut restored = Stm32f103System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(restored.snapshot().pwr, [0x1f3, 0x100]);
    restored.cpu_write32(enable, 1 << 28).unwrap();
    assert_eq!(restored.cpu_read32(PWR_BASE), Ok(0x1f3));
    assert_eq!(restored.cpu_read32(PWR_BASE + 4), Ok(0x100));
    restored.cpu_write32(RCC_BASE + 0x10, 1 << 28).unwrap();
    assert_eq!(restored.snapshot().pwr, [0, 0]);
}
