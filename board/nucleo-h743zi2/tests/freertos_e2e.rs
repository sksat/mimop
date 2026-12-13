use essiun_core::{board::BoardSystem, state::SaveState, time::Tick};
use essiun_nucleo_h743zi2::NucleoH743zi2System as Board;
use essiun_testkit::firmware::build_h743_freertos;

#[test]
fn queue_and_callee_saved_d_registers() {
    let Some(elf) = build_h743_freertos(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let boot = || {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        b
    };
    let mut a = boot();
    let mut b = boot();
    let mut lazy = false;
    while b.soc().current_tick().0 < 150_000 {
        assert!(b.step_one(), "{}", b.debug_summary());
        let fpccr = b.soc().scs().fpccr();
        // PM0253 EXC_RETURN selects an extended Thread frame on PSP.
        lazy |= b.soc().cpu().exception_number == 14
            && b.soc().cpu().lr() == 0xffff_ffed
            && fpccr & 0xc000_0001 == 0xc000_0001;
    }
    a.run_until(b.soc().current_tick());
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
    assert!(lazy, "no lazy FP frame");
    for board in [&mut a, &mut b] {
        board.run_until(Tick(500_000));
        assert!(!board.is_halted(), "{}", board.debug_summary());
        assert_eq!(board.sys_clk_hz(), 64_000_000);
        let scs = board.snapshot().scs;
        assert_eq!(scs.systick_csr & 7, 7);
        assert_eq!(scs.systick_rvr + 1, 64_000);
    }
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
    let frames = a.take_vcp_tx();
    assert_eq!(frames, b.take_vcp_tx());
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        include_bytes!("firmware-freertos/expected")
    );
}
