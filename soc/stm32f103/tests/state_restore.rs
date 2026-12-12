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
