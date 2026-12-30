//! Contracts comparing the two MB1364 profiles.
use mimop_core::{
    board::BoardSystem,
    board_io::BoardInput,
    state::{SaveState, peek_state_header},
    time::Tick,
    usb::Status,
};
use mimop_nucleo_h743zi2::NucleoH743zi2System;
use mimop_nucleo_h753zi::NucleoH753ziSystem;
use mimop_testkit::ethernet::*;
#[test]
fn mb1364_hello_is_identical() {
    let Some(elf) = mimop_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    let mut a = NucleoH743zi2System::new();
    let mut b = mimop_nucleo_h753zi::NucleoH753ziSystem::new();
    a.load_elf(&elf).unwrap();
    b.load_elf(&elf).unwrap();
    assert_eq!(b.board_name(), "nucleo-h753zi");
    assert_eq!(b.soc().peek(0x1ff1_e8c0, 4), Some(0x4837_3533));
    a.run_until(Tick(100000));
    assert!(!a.is_halted(), "{}", a.debug_summary());
    b.run_until(Tick(100000));
    assert!(!b.is_halted());
    assert_eq!(a.current_tick(), b.current_tick());
    let frames = a.take_vcp_tx();
    assert!(!frames.is_empty());
    assert_eq!(frames, b.take_vcp_tx());
}
#[test]
fn rejects_other_part_atomically() {
    let mut a = NucleoH743zi2System::new();
    let mut b = mimop_nucleo_h753zi::NucleoH753ziSystem::new();
    let first = a.save_state().unwrap();
    let second = b.save_state().unwrap();
    let header = peek_state_header(&second).unwrap();
    assert_eq!(header.id, "nucleo-h753zi");
    assert_eq!(header.schema_version, 22);
    assert!(matches!(
        a.restore_state(&second),
        Err(mimop_core::state::StateError::IdMismatch { .. })
    ));
    assert!(b.restore_state(&first).is_err());
    assert_eq!(a.save_state().unwrap(), first);
    assert_eq!(b.save_state().unwrap(), second);
    b.restore_state(&second).unwrap();
}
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
fn eth_ping() {
    use mimop_nucleo_h743zi2::H743zi2;
    use mimop_nucleo_h753zi::H753zi;
    use mimop_stm32h743::mb1364::{Mb1364, Model};
    fn exercise<M: Model>(elf: &[u8]) {
        let mut b = Mb1364::<M>::new();
        b.load_elf(elf).unwrap();
        b.plug_ethernet();
        let mut exchange = |input: Option<Vec<u8>>, ticks| {
            if let Some(frame) = input {
                b.push_ethernet_frame(frame).unwrap();
            }
            b.run_until(Tick(b.current_tick().0 + ticks));
            assert!(!b.is_halted(), "{}", b.debug_summary());
            b.take_ethernet_frames()
                .into_iter()
                .map(|f| f.data)
                .collect::<Vec<_>>()
        };
        let request = exchange(None, 6_550_000);
        assert_eq!(request.len(), 1);
        assert_eq!(&request[0][..6], &[255; 6]);
        assert_eq!(&request[0][38..42], &[192, 168, 1, 1]);
        assert_eq!(exchange(None, 6_400_000), request);
        let ping = exchange(Some(arp_reply()), 300_000);
        assert_eq!(ping.len(), 1);
        check_ping(&ping[0], 1);
        assert_eq!(exchange(None, 6_400_000), ping);
        for offset in [16, 24, 42] {
            let mut bad = EMBASSY.echo_request(b"bad");
            bad[offset] ^= 1;
            assert!(exchange(Some(bad), 20_000).is_empty());
        }
        let payload = [0xab; 1472];
        let echo = exchange(Some(EMBASSY.echo_request(&payload)), 250_000);
        assert_eq!(echo.len(), 1);
        EMBASSY.check_echo(&echo[0], &payload);
        let arp = exchange(Some(arp_request()), 30_000);
        assert_eq!(arp.len(), 1);
        check_arp(&arp[0]);
        assert!(b.leds()[0]);
        assert_eq!(
            b.drain_uart_tx(0),
            b"ready\r\nlink up\r\narp 192.168.1.1 is 02:00:00:00:00:02\r\n"
        );
        b.unplug_ethernet();
        b.run_until(Tick(b.current_tick().0 + 100_000));
        assert!(!b.leds()[0]);
        b.plug_ethernet();
        b.run_until(Tick(b.current_tick().0 + 6_550_000));
        assert_eq!(b.take_ethernet_frames()[0].data, request[0]);
    }
    let Some(elf) = mimop_testkit::firmware::build_h743_eth_ping() else {
        return;
    };
    exercise::<H743zi2>(&elf);
    exercise::<H753zi>(&elf);
}

use mimop_core::board::BoardSignals as _;
