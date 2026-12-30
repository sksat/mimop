use mimop_core::{board::BoardSystem, state::SaveState};
use mimop_core::{board_io::BoardInput, time::Tick, usb::Status};
use mimop_nucleo_h743zi2::{NucleoH743zi2System, NucleoH753ziSystem};

#[test]
fn user_connector() {
    const RCC: u32 = 0x5802_4400;
    const GPIOA: u32 = 0x5802_0000;
    const PWR: u32 = 0x5802_4800;
    const FS: u32 = 0x4008_0000;
    for s in [
        NucleoH743zi2System::new().soc_mut().bus_mut().clone(),
        NucleoH753ziSystem::new().soc_mut().bus_mut().clone(),
    ] {
        use mimop_core::{bus::BusAccessor, usb::UsbHost};
        let mut bus = s;
        bus.set_cable(true);
        assert_eq!(bus.read32(&(), FS + 60), Ok(0));
        let cr = bus.read32(&(), RCC).unwrap();
        for (a, v) in [
            (RCC, cr | 1 << 12),
            (RCC + 0x54, 3 << 20),
            (RCC + 0xd8, 1 << 27 | 1 << 25),
            (RCC + 0xe0, 1),
            (PWR + 12, 2 | 1 << 24),
            (GPIOA, 10 << 22),
            (GPIOA + 36, 0xaa << 12),
            (FS + 12, 1 << 30 | 1 << 6),
            (FS, 0xc0),
            (FS + 56, 1 << 16),
            (FS + 0x804, 0),
        ] {
            bus.write32(&(), a, v).unwrap();
        }
        assert_eq!(bus.read32(&(), FS + 60), Ok(0x2300));
        assert_eq!(bus.read32(&(), 0x4004003c), Ok(0x2300));
        bus.sync(Tick(1));
        assert_eq!(bus.status(), Status::Debounce);
        bus.sync(Tick(6_400_010));
        assert_eq!(bus.status(), Status::Reset);
        assert_ne!(bus.read32(&(), FS + 20).unwrap() & 1 << 12, 0);
        bus.write32(&(), RCC + 0x80, 1 << 27).unwrap();
        assert_eq!(bus.status(), Status::Detached);
    }
    assert!(NucleoH743zi2System::new().usb().is_some());
    assert!(NucleoH753ziSystem::new().usb().is_some());
}
#[test]
fn embassy_cdc() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = root.join("target");
    let triple = "thumbv7em-none-eabihf";
    assert!(
        std::process::Command::new(env!("CARGO"))
            .current_dir(root.join("tests/firmware-usb/h743"))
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
    let elf = std::fs::read(target.join(triple).join("debug/usb-h743")).unwrap();
    let mut b = NucleoH743zi2System::new();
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
        assert_eq!(b.usb().unwrap().receive(), data);
    }
}
