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
    assert!(s.bus.access(BASE + 0x26, 1, Some(128)).is_err());
    assert!(s.bus.access(BASE + 0x2a, 1, Some(4)).is_err());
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
