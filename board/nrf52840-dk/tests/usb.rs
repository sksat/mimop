use mimop::{
    board::{Board, BoardInput},
    state::SaveState,
    time::Tick,
    usb::Status,
};
use mimop_nrf52840_dk::Nrf52840Dk;
use mimop_testkit::firmware::build_nrf;
use mimop_xiao_nrf52840::XiaoNrf52840;

fn exercise<B: Board + BoardInput + Default + SaveState>(elf: &[u8]) {
    let mut a = B::default();
    a.load_elf(elf).unwrap();
    a.usb().unwrap().set_cable(true);
    for end in [10_000_000, 21_000_000, 32_000_000] {
        a.run_until(Tick(end));
        assert!(!a.is_halted(), "{}", a.debug_summary());
        assert_eq!(
            a.usb().unwrap().status(),
            Status::Ready,
            "{}",
            a.debug_summary()
        );
        a.usb().unwrap().set_dtr(false);
        a.run_until(Tick(end + 200_000));
        a.usb().unwrap().set_dtr(true);
        let input: Vec<_> = (0..if end == 21_000_000 { 64 } else { 193 })
            .map(|i| b'A' + (i % 26) as u8)
            .collect();
        assert_eq!(a.usb().unwrap().send(&input), input.len());
        a.run_until(Tick(end + 210_000));
        let state = a.save_state().unwrap();
        let mut b = B::default();
        b.restore_state(&state).unwrap();
        if end == 10_000_000 {
            for _ in 0..50_000 {
                assert!(b.step_one());
            }
            a.run_until(Tick(end + 260_000));
            assert!(a.save_state().unwrap() == b.save_state().unwrap());
        }
        a.run_until(Tick(end + 800_000));
        for t in (b.current_tick().0..end + 800_000).step_by(17011) {
            b.run_until(Tick(t))
        }
        b.run_until(Tick(end + 800_000));
        assert!(!a.is_halted(), "{}", a.debug_summary());
        assert!(a.save_state().unwrap() == b.save_state().unwrap());
        assert_eq!(a.usb().unwrap().receive(), input, "{}", a.debug_summary());
        if end == 10_000_000 {
            a.usb().unwrap().set_cable(false);
            a.run_until(Tick(end + 900_000));
            assert_eq!(a.usb().unwrap().status(), Status::Detached);
            a.usb().unwrap().set_cable(true);
        } else if end == 21_000_000 {
            a.reset().unwrap()
        }
    }
}
fn run(dir: &str, bin: &str) {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), dir, bin) else {
        return;
    };
    exercise::<Nrf52840Dk>(&elf);
    exercise::<XiaoNrf52840>(&elf);
}
#[test]
fn hal() {
    run("firmware-hal", "nrf-serial")
}
#[test]
fn embassy() {
    run("firmware-embassy", "nrf-cdc")
}
