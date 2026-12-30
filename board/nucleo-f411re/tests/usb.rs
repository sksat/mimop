use mimop_core::{board_io::BoardInput, state::SaveState, time::Tick, usb::Status};
use mimop_nucleo_f411re::NucleoF411reSystem as Board;
#[test]
fn external_connector() {
    let mut b = Board::new();
    assert!(b.usb().is_none());
    b.wire_usb_pa11_pa12();
    b.usb().unwrap().set_cable(true);
    assert_eq!(b.usb().unwrap().status(), Status::Detached);
    assert_eq!(b.soc().bus().next_event(), None);
    let s = b.soc_mut();
    assert_eq!(s.cpu_read32(0x5000003c), Ok(0));
    s.cpu_write32(0x40023834, 128).unwrap();
    assert_eq!(s.cpu_read32(0x5000003c), Ok(0x1200));
    s.cpu_write32(0x50000038, 0x210000).unwrap();
    assert!(s.bus_mut().take_unsupported().unwrap().contains("48 MHz"));
    s.cpu_write32(0x40023814, 128).unwrap();
    s.cpu_write32(0x40023814, 0).unwrap();
    assert_eq!(s.cpu_read32(0x50000038), Ok(0));
}
#[test]
fn hal_echo() {
    let mut b = Board::with_st_link_mco(true);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = root.join("target");
    let triple = "thumbv7em-none-eabihf";
    let status = std::process::Command::new(env!("CARGO"))
        .current_dir(root.join("tests/firmware-usb/f411"))
        .args([
            "build",
            "-j4",
            "--offline",
            "--locked",
            "--target",
            triple,
            "--target-dir",
        ])
        .arg(&target)
        .status()
        .unwrap();
    assert!(status.success());
    let dir = target.join(triple).join("debug");
    let mut original = mimop_stm32f411::system::Stm32f411System::new(Some(25_000_000));
    original
        .load_elf(&std::fs::read(dir.join("usb-serial-poll")).unwrap())
        .unwrap();
    original.bus_mut().wire_usb_pa11_pa12();
    original.bus_mut().usb_connector().unwrap().set_cable(true);
    original
        .bus_mut()
        .usb_connector()
        .unwrap()
        .send(&[b'b'; 129]);
    original.run_until(Tick(10_000_000));
    assert!(!original.is_halted(), "{:?}", original.halt_reason());
    let host = original.bus_mut().usb_connector().unwrap();
    assert_eq!(host.status(), Status::Ready);
    assert_eq!(host.receive(), [b'B'; 129]);
    let elf = std::fs::read(dir.join("usb-f411")).unwrap();
    b.wire_usb_pa11_pa12();
    mimop_core::board::BoardSystem::load_elf(&mut b, &elf).unwrap();
    b.usb().unwrap().set_cable(true);
    for i in 1..=120 {
        let s = b.soc_mut();
        s.run_until(Tick(i * 100000));
        assert!(
            !s.is_halted(),
            "{:?} pc {:x}",
            s.halt_reason(),
            s.cpu().pc()
        );
        if b.usb().unwrap().status() == Status::Ready {
            break;
        }
    }
    assert_eq!(b.usb().unwrap().status(), Status::Ready);
    for n in [64, 149] {
        b.usb().unwrap().send(&vec![b'a'; n]);
        let t = b.soc().current_tick().0;
        b.soc_mut().run_until(Tick(t + 50000));
        let state = b.save_state().unwrap();
        for _ in 0..2000 {
            b.soc_mut().step_one();
        }
        let expected = b.save_state().unwrap();
        b.restore_state(&state).unwrap();
        b.soc_mut().run_until(Tick(t + 52000));
        assert!(b.save_state().unwrap() == expected);
        b.soc_mut().run_until(Tick(t + 1000000));
        assert_eq!(b.usb().unwrap().receive(), vec![b'A'; n]);
    }
}
