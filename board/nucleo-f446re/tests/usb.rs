use mimop_core::{
    board::Board as BoardTrait, board_io::BoardInput, state::SaveState, time::Tick, usb::Status,
};
use mimop_nucleo_f446re::NucleoF446re as Board;
#[test]
fn hal_cdc() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = root.join("target");
    let triple = "thumbv7em-none-eabihf";
    assert!(
        std::process::Command::new(env!("CARGO"))
            .current_dir(root.join("tests/firmware-usb/f446"))
            .args([
                "build",
                "-j4",
                "--locked",
                "--offline",
                "--target",
                triple,
                "--target-dir"
            ])
            .arg(&target)
            .status()
            .unwrap()
            .success()
    );
    let elf = std::fs::read(target.join(triple).join("debug/usb-f446")).unwrap();
    let mut b = Board::with_st_link_mco(true);
    assert!(b.usb().is_none());
    b.wire_usb_pa11_pa12();
    b.load_elf(&elf).unwrap();
    b.usb().unwrap().set_cable(true);
    for i in 1..=120 {
        b.run_until(Tick(i * 100000));
        assert!(
            !b.is_halted(),
            "{:?} {:x}",
            b.soc().halt_reason(),
            b.soc().cpu().pc()
        );
        if b.usb().unwrap().status() == Status::Ready {
            break;
        }
    }
    assert_eq!(b.usb().unwrap().status(), Status::Ready);
    for n in [64, 149] {
        let data: Vec<u8> = (0..n).collect();
        b.usb().unwrap().send(&data);
        let t = b.soc().current_tick().0;
        // At 48 MHz a 64-byte OUT occupies (93 + 8*64) * 4 ticks.
        // Save after the token and cross its ACK in both execution modes.
        let split = loop {
            let token = b.soc().bus().next_event().unwrap();
            assert!(token.0 < t + 100_000);
            let split = Tick(token.0 + 1);
            b.run_until(split);
            if b.soc().bus().next_event() == Some(Tick(token.0 + 2420)) {
                break split;
            }
        };
        let state = b.save_state().unwrap();
        for _ in 0..3000 {
            b.step_one();
        }
        let expected = b.save_state().unwrap();
        b.restore_state(&state).unwrap();
        b.run_until(Tick(split.0 + 3000));
        assert!(b.save_state().unwrap() == expected);
        b.run_until(Tick(t + 1000000));
        assert!(!b.is_halted(), "{:?}", b.soc().halt_reason());
        assert_eq!(b.usb().unwrap().receive(), data.to_ascii_uppercase());
    }
}
