use super::*;
use crate::System;
use mimop::usb::link::Peer;

const BASE: u32 = 0x40023400;
fn write(s: &mut System, o: u32, v: u32) {
    s.bus
        .access(BASE + o, if matches!(o, 24 | 28) { 2 } else { 1 }, Some(v))
        .unwrap();
}
fn read(s: &mut System, o: u32) -> u32 {
    s.bus.access(BASE + o, 1, None).unwrap()
}

fn connected(peer: Peer) -> System {
    let mut s = System::default();
    s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    s.bus.access(0x40021004, 4, Some(0)).unwrap();
    s.bus.access(0x40021018, 4, Some(17)).unwrap();
    s.bus.access(0x40010018, 4, Some(128)).unwrap();
    let low = peer.low_speed();
    write(&mut s, 0, if low { 0xc9 } else { 0x89 });
    write(&mut s, 2, 0x1b);
    s.set_usb_peer(Some(peer)).unwrap();
    // RM §8, AFIO_CTLR. Host detection requires both GPIO pull-downs.
    assert_eq!(read(&mut s, 5) & 1, 0);
    s.bus.access(0x4001101c, 4, Some(0x44444488)).unwrap();
    assert_eq!(read(&mut s, 5) & 3, if low { 3 } else { 1 });
    assert_eq!(read(&mut s, 1) & 48, if low { 16 } else { 32 });
    assert_ne!(read(&mut s, 6) & 1, 0);
    assert!(s.bus.usb_irq());
    write(&mut s, 6, 1);
    assert!(!s.bus.usb_irq());
    let port = read(&mut s, 1);
    write(&mut s, 1, port | 2);
    assert_ne!(read(&mut s, 5) & 8, 0);
    s.run_until(480_001).unwrap();
    for (o, v) in [
        (1, if low { 5 } else { 1 }),
        (13, 0x48),
        (24, 0x100),
        (28, 0x200),
        (0x26, 64),
    ] {
        write(&mut s, o, v);
    }
    s
}
fn transaction(s: &mut System, pid: u32) -> u32 {
    write(s, 6, 2);
    write(s, 0x28, pid);
    assert_eq!(read(s, 6) & 32, 0);
    s.run_until(s.now + 6000).unwrap();
    assert_eq!(read(s, 6) & 34, 34);
    let response = read(s, 7);
    write(s, 0x28, 0);
    response
}
fn setup(s: &mut System, bytes: [u8; 8]) {
    s.bus.ram[0x200..0x208].copy_from_slice(&bytes);
    write(s, 0x2c, 8);
    write(s, 0x2e, 16);
    assert_eq!(transaction(s, 0xd0) & 15, 2);
    assert_eq!(read(s, 0x2e), 0x50);
    write(s, 0x2a, 0x90);
}
fn configure(s: &mut System) {
    setup(s, [0, 5, 7, 0, 0, 0, 0, 0]);
    assert_eq!(transaction(s, 0x90), 0x4b);
    write(s, 3, 7);
    setup(s, [0, 9, 1, 0, 0, 0, 0, 0]);
    assert_eq!(transaction(s, 0x90), 0x4b);
}

// RM §§18.2.1.4–7, 18.2.3.1–9, tables 18-5 and 18-6.
#[test]
fn cdc_host() {
    let mut s = connected(Peer::cdc());
    setup(&mut s, [128, 6, 0, 1, 0, 0, 8, 0]);
    assert_eq!(transaction(&mut s, 0x90), 0x4b);
    assert_eq!(&s.bus.ram[256..258], &[18, 1]);
    write(&mut s, 0x2c, 0);
    assert_eq!(transaction(&mut s, 0x10) & 15, 2);
    configure(&mut s);
    assert_eq!(transaction(&mut s, 0x92), 10);
    assert_eq!(transaction(&mut s, 0x93), 14);
    write(&mut s, 13, 0x59);
    write(&mut s, 0x2e, 16);
    write(&mut s, 0x2c, 3);
    s.bus.ram[512..515].copy_from_slice(b"abc");
    s.bus.ram[576..579].copy_from_slice(b"def");
    for _ in 0..2 {
        assert_eq!(transaction(&mut s, 0x12) & 15, 2);
    }
    let d = s.usb_peer_mut().unwrap();
    assert_eq!(d.take_output(), b"abcdef");
    d.enqueue(b"12").unwrap();
    d.enqueue(b"34").unwrap();
    assert_eq!(transaction(&mut s, 0x92), 0x43);
    assert_eq!(transaction(&mut s, 0x92), 0x4b);
    assert_eq!(&s.bus.ram[256..258], b"12");
    assert_eq!(&s.bus.ram[320..322], b"34");
    assert_eq!(read(&mut s, 8), 2);
    assert_ne!(read(&mut s, 6) & 8, 0);
    assert!(s.usb_peer_mut().unwrap().last_frame().is_some());
    write(&mut s, 3, 8);
    assert_eq!(transaction(&mut s, 0x92), 0);
    s.set_usb_peer(None).unwrap();
    assert_eq!(read(&mut s, 1) & 1, 0);
    assert_ne!(read(&mut s, 6) & 1, 0);
}

// RM §§18.2.1.1, 18.2.3.1, 18.2.3.7. Preserve a low-speed IN until its handshake.
#[test]
fn keyboard_host() {
    let mut s = connected(Peer::keyboard());
    configure(&mut s);
    let report = [2, 0, 4, 0, 0, 0, 0, 0];
    s.usb_peer_mut().unwrap().enqueue(&report).unwrap();
    write(&mut s, 6, 2);
    write(&mut s, 0x28, 0x91);
    s.run_until(s.now + 900).unwrap();
    assert_eq!(read(&mut s, 6) & 2, 0);
    s.step_one().unwrap();
    let mut fast = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 12u32;
    for _ in 0..24 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..100 + seed % 300 {
            s.step_one().unwrap();
        }
        fast.run_until(s.now).unwrap();
        assert_eq!(s, fast);
    }
    assert_eq!(&s.bus.ram[256..264], &report);
    assert_eq!(read(&mut s, 7), 0x43);
    assert_eq!(read(&mut s, 0x2a), 0x90);
    s.usb_peer_mut().unwrap().enqueue(&[0; 8]).unwrap();
    write(&mut s, 0x2a, 16);
    assert_eq!(transaction(&mut s, 0x91), 11);
    assert_eq!(read(&mut s, 0x2a), 16);
    assert_eq!(&s.bus.ram[256..264], &report);
}

// RM §§18.2.1.1, 18.2.1.5–6. A queued token waits for W1C. Lost
// packets do not advance either end's toggle.
#[test]
fn busy_and_fifo_error() {
    let mut s = connected(Peer::cdc());
    configure(&mut s);
    s.usb_peer_mut().unwrap().enqueue(b"pending").unwrap();
    write(&mut s, 2, 16);
    write(&mut s, 0x28, 0x92);
    s.run_until(s.now + 1200).unwrap();
    assert_eq!(read(&mut s, 7), 0x4b);
    assert!(s.usb_host_fifo_overflow().is_err());
    write(&mut s, 6, 2);
    s.usb_host_fifo_overflow().unwrap();
    s.run_until(s.now + 1200).unwrap();
    assert_eq!(read(&mut s, 6) & 18, 18);
    assert_eq!(read(&mut s, 7), 0);
    assert!(s.bus.usb_irq());
    write(&mut s, 6, 16);
    assert!(!s.bus.usb_irq());
    assert_eq!(transaction(&mut s, 0x92), 0x43);
    assert_eq!(&s.bus.ram[256..263], b"pending");
    let port = read(&mut s, 1);
    write(&mut s, 1, port | 2);
    write(&mut s, 1, 1);
    assert_eq!(transaction(&mut s, 0x92), 0);
    assert!(s.bus.access(BASE + 24, 2, Some(3)).is_err());
    assert!(s.bus.access(BASE + 0x26, 1, Some(32)).is_err());
    assert!(s.bus.access(BASE + 0x2a, 1, Some(2)).is_err());
}

// RM §§18.2.1.5–7, 18.2.3.6–9. EP0 switches direction after the data stage.
#[test]
fn class_requests_and_irq45() {
    let mut s = connected(Peer::cdc());
    configure(&mut s);
    setup(&mut s, [33, 32, 0, 0, 0, 0, 7, 0]);
    let coding = [0x80, 0x25, 0, 0, 0, 0, 8];
    s.bus.ram[512..519].copy_from_slice(&coding);
    write(&mut s, 0x2c, 7);
    assert_eq!(transaction(&mut s, 0x10), 2);
    assert_eq!(transaction(&mut s, 0x90), 0x4b);
    setup(&mut s, [161, 33, 0, 0, 0, 0, 7, 0]);
    assert_eq!(transaction(&mut s, 0x90), 0x4b);
    assert_eq!(&s.bus.ram[256..263], &coding);
    assert_ne!(s.hart.pfic.access(0x24, 4, None).unwrap() & (1 << 13), 0);
    let mut s = connected(Peer::keyboard());
    configure(&mut s);
    setup(&mut s, [129, 6, 0, 34, 0, 0, 16, 0]);
    assert_eq!(transaction(&mut s, 0x90), 0x4b);
    assert_eq!(&s.bus.ram[256..260], &[5, 1, 9, 6]);
    assert_eq!(transaction(&mut s, 0x90), 0x43);
    assert_eq!(read(&mut s, 8), 8);
    assert_eq!(transaction(&mut s, 0x11), 14);
}

// RM §§18.2.3.7–9 and tables 18-5/6. ISO has no handshake or retry.
#[test]
fn iso_stream() {
    let mut s = connected(Peer::isochronous());
    configure(&mut s);
    write(&mut s, 0x26, 0);
    write(&mut s, 0x2a, 4);
    write(&mut s, 0x2e, 1);
    write(&mut s, 0x2c, 3);
    for payload in [b"abc", b"def"] {
        s.bus.ram[512..515].copy_from_slice(payload);
        assert_eq!(transaction(&mut s, 0x12), 0);
    }
    assert_eq!(s.usb_peer_mut().unwrap().take_output(), b"abcdef");
    for payload in [b"one", b"two"] {
        s.usb_peer_mut().unwrap().enqueue(payload).unwrap();
    }
    write(&mut s, 6, 2);
    write(&mut s, 0x28, 0x92);
    s.run_until(s.now + 100).unwrap();
    let mut fast = System::from_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 17u32;
    for _ in 0..30 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 29 {
            s.step_one().unwrap();
        }
        fast.run_until(s.now).unwrap();
        assert_eq!(fast, s);
    }
    assert_eq!(read(&mut s, 7), 0x43);
    assert_eq!(&s.bus.ram[256..259], b"one");
    assert_eq!(transaction(&mut s, 0x92), 0x43);
    assert_eq!(&s.bus.ram[256..259], b"two");
    assert_eq!(transaction(&mut s, 0x92), 0);
    assert_eq!(read(&mut s, 8), 0);
    write(&mut s, 6, 2);
    assert!(s.bus.access(BASE + 0x28, 1, Some(0x90)).is_err());
}

// RM §§18.2.1.1, 18.2.3.1, 18.2.3.5. Root DP stays high for a hub.
#[test]
fn pre_keyboard() {
    let mut s = connected(Peer::cdc());
    s.set_usb_peer_behind_hub(Peer::keyboard()).unwrap();
    assert_eq!(read(&mut s, 1) & 48, 32);
    assert_eq!(read(&mut s, 5) & 3, 1);
    write(&mut s, 0, 0xc9);
    write(&mut s, 1, 5);
    assert_eq!(transaction(&mut s, 0x91), 0);
    write(&mut s, 0x26, 192);
    configure(&mut s);
    s.usb_peer_mut().unwrap().enqueue(&[17; 8]).unwrap();
    assert_eq!(transaction(&mut s, 0x91), 0x43);
    assert_eq!(&s.bus.ram[256..264], &[17; 8]);
    assert_eq!(read(&mut s, 1) & 48, 32);
}

// RM §§18.2.1.1, 18.2.1.4, 18.2.3.1. Forced states override idle and inhibit SOF.
#[test]
fn line_states() {
    for peer in [Peer::cdc(), Peer::keyboard()] {
        let low = peer.low_speed();
        let mut s = connected(peer);
        let base = if low { 0xc9 } else { 0x89 };
        let j = if low { 16 } else { 32 };
        for (mode, level) in [(16, 0), (32, j), (48, 48 - j), (0, j)] {
            write(&mut s, 0, base | mode);
            assert_eq!(read(&mut s, 1) & 48, level);
            assert_eq!(read(&mut s, 5) & 2, level >> 3 & 2);
            if mode != 0 {
                for pin in [16, 17] {
                    assert_eq!(
                        s.pad(crate::PortId::C, pin).unwrap().high,
                        level & (16 << (pin - 16)) != 0
                    );
                }
                s.run_until(s.now + 49000).unwrap();
                assert_eq!(read(&mut s, 6) & 8, 0);
            }
        }
    }
}

// RM §§18.2.3.7–9. No ACK slot, and a dropped isochronous packet is never retried.
#[test]
fn iso_no_retry() {
    let mut s = connected(Peer::isochronous());
    configure(&mut s);
    write(&mut s, 0x26, 0);
    write(&mut s, 0x2a, 4);
    s.usb_peer_mut().unwrap().enqueue(b"drop").unwrap();
    s.usb_peer_mut().unwrap().enqueue(b"keep").unwrap();
    write(&mut s, 6, 2);
    write(&mut s, 0x28, 0x92);
    assert_eq!(
        s.bus.usb.device.host.due() - s.bus.cycles,
        (35 + 2 + 35 + 32) * 4
    );
    s.usb_host_fifo_overflow().unwrap();
    s.run_until(s.now + 500).unwrap();
    assert_eq!(read(&mut s, 6) & 18, 18);
    assert_eq!(transaction(&mut s, 0x92), 0x43);
    assert_eq!(&s.bus.ram[256..260], b"keep");
    write(&mut s, 6, 2);
    write(&mut s, 0x2e, 17);
    write(&mut s, 0x2c, 4);
    s.bus.ram[512..516].copy_from_slice(b"out!");
    write(&mut s, 0x28, 0x12);
    assert!(s.usb_peer_mut().unwrap().take_output().is_empty());
    s.run_until(s.now + 500).unwrap();
    assert_eq!(s.usb_peer_mut().unwrap().take_output(), b"out!");
    assert_eq!(read(&mut s, 0x2e), 0x51);
}

// PIOC §3.2 and RM §18.2.3.4. A host cannot transmit bytes from active ROM.
#[test]
fn pioc_host_dma() {
    let mut s = connected(Peer::cdc());
    s.bus.access(0x40026c1c, 1, Some(1)).unwrap();
    write(&mut s, 28, 0x4000);
    write(&mut s, 0x2c, 3);
    assert!(s.bus.access(BASE + 0x28, 1, Some(0x12)).is_err());
}

// CH32X035 RM §18.2.3.1–9. A hub and the LS function have separate addresses.
#[test]
fn enumerate_hub_and_keyboard() {
    let mut s = connected(Peer::hub(mimop::usb::Speed::Full, vec![Peer::keyboard()]).unwrap());
    configure(&mut s);
    for f in [8, 4] {
        setup(&mut s, [35, 3, f, 0, 1, 0, 0, 0]);
        assert_eq!(transaction(&mut s, 0x90), 0x4b);
    }
    s.run_until(s.now + 480001).unwrap();
    write(&mut s, 3, 0);
    write(&mut s, 0, 0xc9);
    write(&mut s, 1, 5);
    write(&mut s, 0x26, 192);
    setup(&mut s, [128, 6, 0, 1, 0, 0, 8, 0]);
    assert_eq!(transaction(&mut s, 0x90), 0x4b);
    assert_eq!(&s.bus.ram[256..258], &[18, 1]);
}

// RM §§18.2.2–3. One owner clocks both harts and both USB DMA engines.
#[test]
fn second_board() {
    let mut h = connected(Peer::cdc());
    let mut d = System::default();
    d.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
    d.bus.access(0x40021004, 4, Some(0)).unwrap();
    d.bus.access(0x40021018, 4, Some(17)).unwrap();
    d.bus.access(0x40010018, 4, Some(132)).unwrap();
    write(&mut d, 0, 0x21);
    write(&mut d, 1, 1);
    h.set_usb_board(d).unwrap();
    write(&mut h, 1, 1);
    h.bus.ram[512..520].copy_from_slice(&[128, 6, 0, 1, 0, 0, 8, 0]);
    write(&mut h, 0x2c, 8);
    write(&mut h, 0x28, 0xd0);
    h.run_until(h.now + 100).unwrap();
    let mut fast = System::from_state(&h.save_state().unwrap()).unwrap();
    let mut seed = 17u32;
    for _ in 0..60 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..1 + seed % 37 {
            h.step_one().unwrap()
        }
        fast.run_until(h.now).unwrap();
        assert_eq!(fast, h)
    }
    assert_eq!(
        &h.usb_board().unwrap().bus.ram[..8],
        &[128, 6, 0, 1, 0, 0, 8, 0]
    );
    assert_eq!(read(&mut h, 7), 2);
}
