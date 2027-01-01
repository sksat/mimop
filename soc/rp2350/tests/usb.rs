use mimop::{
    state::SaveState,
    time::Tick,
    usb::{Status, UsbHost},
};
use mimop_rp2350::system::Rp2350System;
use mimop_testkit::firmware::{build_rp2350_embassy_usb, build_rp2350_usb};

fn advance(sys: &mut Rp2350System, ticks: u64) {
    sys.run_until(Tick(sys.current_tick.0 + ticks));
    assert!(
        !sys.is_halted(),
        "{} {:?}",
        sys.debug_summary(),
        sys.halt_reason()
    );
}
fn ready(sys: &mut Rp2350System) {
    for _ in 0..50 {
        advance(sys, 1_000_000);
        if sys.status() == Status::Ready {
            return;
        }
    }
    panic!("{:?} {}", sys.status(), sys.debug_summary())
}
#[test]
fn hello_usb() {
    let Some(fw) = build_rp2350_usb(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut sys = Rp2350System::new();
    sys.load_elf(&fw.hello).unwrap();
    advance(&mut sys, 5_000_000);
    assert_eq!(sys.status(), Status::Detached);
    assert_ne!(word(&sys, 0x5011_004c) & (1 << 16), 0);
    assert!(sys.receive().is_empty());
    sys.set_cable(true);
    ready(&mut sys);
    advance(&mut sys, 150_000_000);
    assert!(
        String::from_utf8(sys.receive())
            .unwrap()
            .contains("Hello, world!")
    );
}
fn check_restore(sys: &mut Rp2350System) {
    let state = sys.save_state().unwrap();
    let mut other = Rp2350System::new();
    other.restore_state(&state).unwrap();
    advance(sys, 200_000);
    for _ in 0..200_000 {
        assert!(other.step_one());
    }
    assert!(sys.save_state().unwrap() == other.save_state().unwrap());
}
fn word(sys: &Rp2350System, addr: u32) -> u32 {
    mimop_rp2350::sysctrl::read(&sys.periph, addr, sys.current_tick.0).unwrap()
}

fn echo(elf: &[u8], dual: bool) {
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).unwrap();
    sys.set_cable(true);
    for _ in 0..45 {
        advance(&mut sys, 1_000_000);
        if sys.status() == Status::Enumerating {
            break;
        }
    }
    // Wait until SET_ADDRESS has committed, before configuration.
    for _ in 0..60 {
        if word(&sys, 0x5011_0000) != 0 {
            break;
        }
        advance(&mut sys, 100_000);
    }
    assert_eq!(word(&sys, 0x5011_0000), 1);
    assert_eq!(sys.status(), Status::Enumerating);
    check_restore(&mut sys);
    ready(&mut sys);
    assert_eq!(sys.extra_functions(), u8::from(dual));
    for n in [1, 63, 64, 65, 1000] {
        let data: Vec<_> = (0..n).map(|i| b'A' + (i % 26) as u8).collect();
        if n == 1000 {
            // Both examples use the first bulk slot for OUT. Save between DATA and ACK.
            let frame = word(&sys, 0x5011_0048);
            for _ in 0..151 {
                advance(&mut sys, 1000);
                if word(&sys, 0x5011_0048) != frame {
                    break;
                }
            }
            assert_ne!(word(&sys, 0x5011_0048), frame);
        }
        sys.send(&data);
        if n == 1000 {
            advance(&mut sys, 10_000);
            assert_eq!(word(&sys, 0x5011_0108), 1);
            check_restore(&mut sys);
        }
        advance(&mut sys, 2_000_000);
        assert_eq!(
            sys.receive(),
            if dual {
                data.to_ascii_lowercase()
            } else {
                data
            },
            "{n}"
        );
    }
    sys.set_cable(false);
    assert_eq!(sys.status(), Status::Detached);
    advance(&mut sys, 500_000);
    sys.set_cable(true);
    ready(&mut sys);
    sys.send(&[42; 1000]);
    advance(&mut sys, 30_000);
    mimop_rp2350::sysctrl::write(
        &mut sys.periph,
        0x4001_8008,
        1,
        mimop_rp_common::write_kind::WriteKind::Normal,
        sys.current_tick.0,
    );
    sys.inject_watchdog_reset();
    assert_eq!(sys.status(), Status::Detached);
    ready(&mut sys);
    advance(&mut sys, 2_000_000);
    let remaining = sys.receive();
    assert!(!remaining.is_empty() && remaining.iter().all(|&x| x == 42));
    sys.send(b"after");
    advance(&mut sys, 500_000);
    assert_eq!(sys.receive(), b"after");
}
#[test]
fn tinyusb() {
    if let Some(fw) = build_rp2350_usb(env!("CARGO_MANIFEST_DIR")) {
        echo(&fw.dual_ports, true)
    }
}
#[test]
fn embassy() {
    if let Some(fw) = build_rp2350_embassy_usb(env!("CARGO_MANIFEST_DIR")) {
        echo(&fw, false)
    }
}

type System = Rp2350System;
const BOARD: &str = "pico2";
#[path = "../../rp2040/tests/firmware-usb/contract.rs"]
mod contract;
