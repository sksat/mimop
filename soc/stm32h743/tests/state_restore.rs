mod common;

use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32h743::system::Stm32h743System;

#[test]
fn continue_mid_sleep() {
    let mut s = common::program(&[0xbf30, 0x3001, 0xe7fc]);
    s.cpu_write32(0xe000_e014, 31).unwrap();
    s.cpu_write32(0xe000_e010, 7).unwrap();
    s.run_until(Tick(21));
    assert!(s.is_sleeping());
    let mut decoded = Stm32h743System::new(None);
    decoded.restore_state(&s.save_state().unwrap()).unwrap();
    let mut copies = [
        decoded,
        s.fork().unwrap(),
        Stm32h743System::from_state(s.to_state().unwrap()).unwrap(),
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
fn resume_serial_fp_cache_and_lenient_state() {
    use essiun_core::board::MmioPolicy;
    use essiun_stm32h743::usart::UsartId::Usart3;
    let mut s = common::program(&[0x6008, 0xe7fe]);
    s.set_mmio_policy(MmioPolicy::Lenient);
    s.cpu_mut().r[..2].copy_from_slice(&[42, 0x40003808]);
    s.cpu_mut().s[31] = 0x40400000;
    s.cpu_write32(0xe000_ed88, 0xf00000).unwrap();
    s.cpu_write32(0xe000_ed84, 1).unwrap();
    common::serial(&mut s, 13);
    s.cpu_write32(common::U + 40, 65).unwrap();
    assert!(s.push_rx(Usart3, 66, Tick(1100)));
    s.run_until(Tick(1500));
    let mut copy = Stm32h743System::new(None);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(copy.snapshot(), s.snapshot());
    assert_eq!(copy.lenient_mmio_warnings(), s.lenient_mmio_warnings());
    assert_eq!(copy.cpu_read32(0x40003808), Ok(42));
    assert_eq!(copy.cpu_read32(0xe000_ed80), Ok(0xf01fe009));
    assert_eq!(copy.cpu_read32(0xe000_ed88), Ok(0xf00000));
    copy.run_until(Tick(2200));
    s.run_until(Tick(2200));
    assert_eq!(copy.snapshot(), s.snapshot());
    let frames = copy.take_tx(Usart3);
    assert_eq!(frames, s.take_tx(Usart3));
    assert_eq!((frames[0].data, frames[0].end), (65, Tick(2000)));
    assert_eq!(copy.cpu_read32(common::U + 36), Ok(66));
}
