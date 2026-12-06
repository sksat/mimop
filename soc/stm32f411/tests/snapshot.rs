use essiun_core::time::Tick;
use essiun_stm32f411::system::Stm32f411System;

fn machine() -> Stm32f411System {
    let mut s = Stm32f411System::new(None);
    let mut image = [0xff; 16];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0xe7feu16.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s
}

#[test]
fn capture_is_pure_and_batch_matches_steps() {
    let mut a = machine();
    let mut b = machine();
    a.cpu_write32(0xe000_e014, 2).unwrap();
    b.cpu_write32(0xe000_e014, 2).unwrap();
    a.cpu_write32(0xe000_e010, 5).unwrap();
    b.cpu_write32(0xe000_e010, 5).unwrap();
    assert_eq!(a.snapshot(), a.snapshot());
    for _ in 0..8 {
        a.step_one();
    }
    b.run_until(Tick(8));
    assert_eq!(a.snapshot(), b.snapshot());
    assert_ne!(a.snapshot().scs.systick_csr & (1 << 16), 0);
    assert_ne!(a.cpu_read32(0xe000_e010).unwrap() & (1 << 16), 0);
}
