// RP2040 §4.1.3.2 and RP2350 §12.7.4.2. Exercise the same host on both chips.
use super::*;
use mimop::usb::Transfer;
fn boot(name: &str) -> Option<System> {
    let elf = mimop_testkit::firmware::build_usb_fixture(env!("CARGO_MANIFEST_DIR"), BOARD, name)?;
    let mut s = System::new();
    s.load_elf(&elf).unwrap();
    s.set_cable(true);
    for _ in 0..60 {
        advance(&mut s, 1_000_000);
        if matches!(s.status(), Status::Ready | Status::NoCdc) {
            return Some(s);
        }
    }
    panic!("{name} {:?} {}", s.status(), s.debug_summary())
}
fn transfer(s: &mut System, t: Transfer) -> Vec<u8> {
    s.submit(t).unwrap();
    for _ in 0..40 {
        advance(s, 160_000);
        if let Some(r) = s.result() {
            return r.unwrap();
        }
    }
    panic!("USB timeout {:?} {}", s.status(), s.debug_summary())
}
#[test]
fn lowlevel_bulk() {
    let Some(mut s) = boot("dev_lowlevel") else {
        return;
    };
    let data = vec![42; 64];
    transfer(
        &mut s,
        Transfer::Out {
            endpoint: 1,
            size: 64,
            data: data.clone(),
        },
    );
    assert_eq!(
        transfer(
            &mut s,
            Transfer::In {
                endpoint: 130,
                size: 64,
                length: 64
            }
        ),
        data
    );
}
#[test]
fn hid_reports() {
    let Some(mut s) = boot("hid_generic_inout") else {
        return;
    };
    let data = vec![37; 64];
    for t in [
        Transfer::Out {
            endpoint: 1,
            size: 64,
            data: data.clone(),
        },
        Transfer::set_report(0, 0, true, data.clone()),
    ] {
        transfer(&mut s, t);
        assert_eq!(
            transfer(
                &mut s,
                Transfer::In {
                    endpoint: 129,
                    size: 64,
                    length: 64
                }
            ),
            data
        );
    }
}
#[test]
fn composite_storage() {
    let Some(mut s) = boot("cdc_msc") else { return };
    assert_eq!(s.status(), Status::Ready);
    let sector = |write| Transfer::Sector {
        input: 131,
        output: 3,
        lba: 4,
        write,
    };
    let data = vec![17; 512];
    // RP2040 §4.1.2.8.3 and RP2350 §12.7.3.8.3. Split a multi-packet write across snapshots.
    s.submit(sector(Some(data.clone()))).unwrap();
    advance(&mut s, 350000);
    let snapshot = s.save_state().unwrap();
    let mut reference = System::new();
    reference.restore_state(&snapshot).unwrap();
    let mut cuts = proptest::test_runner::TestRunner::default();
    use proptest::strategy::{Strategy, ValueTree};
    for _ in 0..5 {
        let n = (1000u64..150000).new_tree(&mut cuts).unwrap().current();
        advance(&mut s, n);
        while reference.current_tick < s.current_tick {
            let _ = reference.step_one();
            assert!(!reference.is_halted());
        }
        assert!(reference.save_state().unwrap() == s.save_state().unwrap());
    }
    advance(&mut s, 2_000_000);
    assert_eq!(s.result(), Some(Ok(vec![])));
    assert_eq!(transfer(&mut s, sector(None)), data);
}

// RP2040 §4.1.2.8.4, RP2350 §12.7.3.8.4.
#[test]
fn remote_wakeup() {
    use mimop::usb::BusEvent;
    let Some(mut s) = boot("hid_composite") else {
        return;
    };
    s.bus_event(BusEvent::Suspend).unwrap();
    advance(&mut s, 600_000);
    assert_ne!(word(&s, 0x5011_0050) & 16, 0);
    s.bus_event(BusEvent::Resume).unwrap();
    advance(&mut s, 400_000);
    assert_eq!(word(&s, 0x5011_0050) & 16, 0);
    transfer(&mut s, Transfer::control([0, 3, 1, 0, 0, 0, 0, 0], vec![]));
    s.bus_event(BusEvent::Suspend).unwrap();
    let before = word(&s, 0x5011_0048);
    advance(&mut s, 4_500_000);
    assert_ne!(word(&s, 0x5011_0048), before);
    assert_eq!(word(&s, 0x5011_0050) & 16, 0);
}

// RP2040 §4.1.2.9 and RP2350 §12.7.3.9. The HCD owns the bus.
#[test]
fn tinyusb_host() {
    let Some(elf) = mimop_testkit::firmware::build_usb_fixture(
        env!("CARGO_MANIFEST_DIR"),
        BOARD,
        "host_cdc_msc_hid",
    ) else {
        return;
    };
    let mut s = System::new();
    s.load_elf(&elf).unwrap();
    s.usb_peer_input("keyboard", &[]).unwrap();
    for _ in 0..110 {
        advance(&mut s, 1_000_000);
        if s.usb_peer_state().unwrap().configured {
            s.usb_peer_input("input", &[0, 0, 4, 0, 0, 0, 0, 0])
                .unwrap();
            let mut stepped = System::new();
            stepped.restore_state(&s.save_state().unwrap()).unwrap();
            let mut seed = 43u32;
            for _ in 0..16 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let ticks = u64::from(seed % 32000 + 1);
                advance(&mut s, ticks);
                for _ in 0..ticks {
                    let _ = stepped.step_one();
                }
                assert_eq!(
                    stepped.usb_peer_state().unwrap().pending,
                    s.usb_peer_state().unwrap().pending
                );
            }
            assert!(stepped.save_state().unwrap() == s.save_state().unwrap());
            advance(&mut s, 8_000_000);
            assert_eq!(s.usb_peer_state().unwrap().pending, 0);
            return;
        }
    }
    panic!(
        "TinyUSB failed to enumerate the keyboard: {}",
        s.debug_summary()
    );
}
