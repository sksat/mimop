fn boot(mut s:System)->System{
    let mut flash = [0u8; 128];
    flash[..4].copy_from_slice(&0x2000_1000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[64..66].copy_from_slice(&0xe7feu16.to_le_bytes());
    s.bus_mut().load_flash(0, &flash);
    s.reset().unwrap();
    s
}
#[test]
fn independent_reset_survives_restore() {
    let mut s = system();
    const RLR: u32 = KR + 8;
    for (a, v) in [(KR, 0xcccc), (KR, 0x5555), (RLR, 3), (KR, 0xaaaa)] {
        s.bus_mut().write32(&(), a, v).unwrap();
    }
    s.run_until(Tick(137));
    let mut other = system();
    other.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(40000));
    for _ in 137..40000 {
        other.step_one();
    }
    for sys in [&mut s, &mut other] {
        assert_ne!(
            sys.bus_mut().read32(&(), RESET_FLAGS).unwrap() & IWDGRSTF,
            0
        );
    }
}
