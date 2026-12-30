use super::*;

// RP2040 §2.5.3.2 and RP2350 §12.6.4.2. PWM advances after DMA.
#[test]
fn pwm_dma_random_windows() {
    let mut a = Rp2350System::new();
    install_idle_b_dot_loop(&mut a);
    a.periph.mark_apb_active();
    a.periph.pwm.write(16, 37);
    a.periph.pwm.write(4, 41);
    a.periph.pwm.write(0, 3);
    for (off, v) in [
        (0, 0x20000100),
        (4, 0x20000200),
        (8, 10000),
        (12, 1 | (32 << 17)),
    ] {
        a.dma.write_reg(off, v, WriteKind::Normal);
    }
    let mut b = Rp2350System::from_state(a.to_state().unwrap()).unwrap();
    let mut seed = 42u32;
    for i in 0..80 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        if i % 10 == 0 {
            for sys in [&mut a, &mut b] {
                sys.periph.pwm.write(8, seed % 32);
                sys.periph.pwm.write(16, (seed >> 8) % 80);
            }
        }
        for _ in 0..1 + seed % 300 {
            a.step_one();
        }
        b.run_until(a.current_tick);
        assert_eq!(a.dma.channel_snapshot(0), b.dma.channel_snapshot(0));
        assert_eq!(a.dma.read_reg(0x800), b.dma.read_reg(0x800));
        if i == 40 {
            b = Rp2350System::from_state(b.to_state().unwrap()).unwrap();
        }
    }
    assert!(a.dma.channel_snapshot(0).remaining < 10000);
    assert!(b.batched_ticks() > 1000);
}
