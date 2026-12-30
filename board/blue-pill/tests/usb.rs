use mimop_blue_pill::BluePill as Board;
use mimop_core::{
    board::Board as BoardTrait, board_io::BoardInput, state::SaveState, time::Tick, usb::Status,
};
#[test]
fn hal_cdc() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = root.join("target");
    let triple = "thumbv7m-none-eabi";
    assert!(
        std::process::Command::new(env!("CARGO"))
            .current_dir(root.join("tests/firmware-usb/f103"))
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
    let elf = std::fs::read(target.join(triple).join("debug/usb-f103")).unwrap();
    let mut b = Board::new();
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
        b.run_until(Tick(t + 50000));
        let state = b.save_state().unwrap();
        for _ in 0..2000 {
            b.step_one();
        }
        let expected = b.save_state().unwrap();
        b.restore_state(&state).unwrap();
        b.run_until(Tick(t + 52000));
        assert!(b.save_state().unwrap() == expected);
        b.run_until(Tick(t + 1000000));
        assert!(!b.is_halted(), "{:?}", b.soc().halt_reason());
        assert_eq!(b.usb().unwrap().receive(), data.to_ascii_uppercase());
    }
}
#[test]
fn r10_disconnect_and_shared_can_memory() {
    let mut b = Board::new();
    b.usb().unwrap().set_cable(true);
    b.soc_mut().bus_mut().set_now(Tick(1));
    assert_eq!(b.usb().unwrap().status(), Status::Debounce);
    let s = b.soc_mut();
    s.cpu_write32(0x40021018, 4).unwrap();
    s.cpu_write32(0x40010804, 0x44414444).unwrap();
    assert_eq!(b.usb().unwrap().status(), Status::Detached);
    let s = b.soc_mut();
    s.cpu_write32(0x40010804, 0x44444444).unwrap();
    s.bus_mut().set_now(Tick(2));
    assert_eq!(b.usb().unwrap().status(), Status::Debounce);
    let s = b.soc_mut();
    s.cpu_write32(0x4002101c, 1 << 23).unwrap();
    s.cpu_write32(0x40005c40, 0).unwrap();
    assert!(s.bus_mut().take_unsupported().unwrap().contains("48 MHz"));
    s.cpu_write32(0x4002101c, (1 << 25) | (1 << 23)).unwrap();
    assert!(s.bus_mut().take_unsupported().unwrap().contains("CAN"));
}
