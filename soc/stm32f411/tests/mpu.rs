use essiun_stm32f411::system::Stm32f411System as System;

fn new() -> System {
    System::new(None)
}

#[path = "../../stm32-mainline/tests/support/m4_mpu.rs"]
mod contract;
use essiun_stm32f411::memory_map::FLASH_SIZE;
const UNMODELLED: u32 = 0x4000_3400;

#[test]
fn negative_execution_priority() {
    use essiun_stm32_mainline::exception::{execution_priority, negative_priority};
    let mut s = new();
    for group in 0..8 {
        s.scs_mut()
            .write(0xe000ed0c, 0x05fa0000 | (group << 8))
            .unwrap();
        for flags in 0..32 {
            for (bit, n) in [(1, 2), (2, 3), (4, 11)] {
                s.scs_mut().set_system_active(n, flags & bit != 0);
            }
            s.cpu_mut().primask = flags & 8 != 0;
            s.cpu_mut().faultmask = flags & 16 != 0;
            for base in [0, 16, 128, 240] {
                s.cpu_mut().basepri = base;
                assert_eq!(
                    execution_priority(s.cpu(), s.scs()) < 0,
                    negative_priority(s.cpu(), s.scs())
                );
            }
        }
    }
}
