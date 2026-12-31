use super::*;
const U: u32 = 0x40002000;
fn write(b: &mut Bus, o: u32, v: u32) {
    b.write32(&(), U + o, v).unwrap()
}
fn read(b: &mut Bus, o: u32) -> u32 {
    b.read32(&(), U + o).unwrap()
}
fn uart() -> Bus {
    let mut b = Bus::default();
    for (o, v) in [
        (0x50c, 6),
        (0x514, 8),
        (0x510, 7),
        (0x508, 5),
        (0x524, 0x10000000),
        (0x500, 8),
    ] {
        write(&mut b, o, v)
    }
    b
}
#[test]
fn shared_slot() {
    let mut b = uart();
    assert!(b.write32(&(), U + 0x500, 4).is_err());
    b.reset();
    assert_eq!(read(&mut b, 0x500), 0);
    assert!(b.write32(&(), 0x40028500, 4).is_err());
    write(&mut b, 0x500, 4);
    assert!(b.read32(&(), U + 0x544).is_err());
}
#[test]
fn dma_and_cts() {
    let mut b = uart();
    b.drive = 128;
    b.level = 128;
    b.inputs();
    for (o, v) in [
        (0x56c, 1),
        (0x544, RAM),
        (0x548, 2),
        (0x304, 256),
        (8, 1),
        (0x544, RAM + 4),
        (0x548, 1),
    ] {
        write(&mut b, o, v)
    }
    assert_eq!(read(&mut b, 0x150), 1);
    assert_eq!(b.next_event(), None);
    b.level = 0;
    b.inputs();
    assert_eq!(b.pads & 64, 0);
    assert_eq!(b.next_event(), Some(Tick(576)));
    b.advance(640);
    assert_eq!(read(&mut b, 0x54c), 1);
    b.advance(1280);
    assert_eq!(read(&mut b, 0x54c), 2);
    assert!(b.uart[0].events.irq());
    write(&mut b, 0x120, 0);
    assert!(!b.uart[0].events.irq());
    write(&mut b, 0x544, RAM + SIZE);
    assert!(b.write32(&(), U + 8, 1).is_err());
}
#[test]
fn ppi_start_and_capture() {
    let mut b = uart();
    for (o, v) in [(0x544, RAM), (0x548, 1)] {
        write(&mut b, o, v)
    }
    for (a, v) in [
        (PPI + 0x510, TIMER[0] + 0x140),
        (PPI + 0x514, U + 8),
        (PPI + 0x518, U + 0x120),
        (PPI + 0x51c, TIMER[0] + 0x44),
        (PPI + 0x504, 3),
        (TIMER[0] + 0x540, 1),
        (TIMER[0], 1),
    ] {
        b.write32(&(), a, v).unwrap()
    }
    let t = b.next_event().unwrap().0;
    b.advance(t);
    b.advance(t + 4);
    assert_eq!(read(&mut b, 0x150), 1);
    b.advance(t + 648);
    assert!(b.read32(&(), TIMER[0] + 0x544).unwrap() > 1);
}
#[test]
fn rx_restart() {
    let mut b = uart();
    for (o, v) in [
        (0x534, RAM),
        (0x538, 1),
        (0x200, 32),
        (0, 1),
        (0x534, RAM + 1),
        (0x14c, 0),
    ] {
        write(&mut b, o, v)
    }
    b.receive(0, 42, true);
    b.advance(640);
    assert_eq!(read(&mut b, 0x108), 1);
    assert_eq!(b.ram[0], 0);
    b.advance(641);
    assert_eq!(b.ram[0], 42);
    assert_eq!(read(&mut b, 0x14c), 1);
}

#[test]
fn stop_flush_and_overrun() {
    let mut b = uart();
    for (o, v) in [(0x534, RAM), (0x538, 2), (0, 1)] {
        write(&mut b, o, v)
    }
    b.receive(0, 7, false);
    b.advance(1);
    write(&mut b, 4, 1);
    assert_eq!(read(&mut b, 0x53c), 1);
    assert_eq!(read(&mut b, 0x110), 1);
    assert_eq!(read(&mut b, 0x144), 0);
    b.advance(641);
    assert_eq!(read(&mut b, 0x144), 1);
    write(&mut b, 0x110, 0);
    write(&mut b, 0x2c, 1);
    assert_eq!(read(&mut b, 0x110), 1);
    assert_eq!(read(&mut b, 0x53c), 0);
    write(&mut b, 0x500, 0);
    write(&mut b, 0x500, 4);
    write(&mut b, 0, 1);
    for byte in 1..=7 {
        b.receive(0, byte, false);
    }
    assert_eq!(read(&mut b, 0x480), 1);
    write(&mut b, 0x480, 1);
    assert_eq!(read(&mut b, 0x480), 0);
    assert_eq!(read(&mut b, 0x518), 1);
    write(&mut b, 8, 1);
    write(&mut b, 0x51c, 42);
    b.advance(1281);
    assert_eq!(b.uart[0].output, [42]);
}

#[test]
fn parity_stop_bits_and_rts() {
    let mut b = uart();
    write(&mut b, 0x56c, 31);
    assert_ne!(b.pads & 32, 0);
    for (o, v) in [(0x534, RAM), (0x538, 1), (0, 1)] {
        write(&mut b, o, v)
    }
    assert_eq!(b.pads & 32, 0);
    b.receive(0, 17, true);
    assert_eq!(b.next_event(), Some(Tick(64)));
    b.advance(769);
    assert_ne!(b.pads & 32, 0);
    assert_eq!(b.ram[0], 17);
    write(&mut b, 0x110, 0);
    b.receive(0, 33, false);
    write(&mut b, 4, 1);
    write(&mut b, 0x534, RAM + 8);
    write(&mut b, 0x2c, 1);
    assert_eq!(b.ram[8], 33);
}
#[test]
fn shared_irq_level() {
    let mut b = uart();
    let mut n = Nvic::new();
    for (o, v) in [(0x544, RAM), (0x548, 1), (0x304, 256), (8, 1)] {
        write(&mut b, o, v)
    }
    b.advance(640);
    b.sample(&mut n);
    assert!(n.line_level(2));
    write(&mut b, 0x500, 0);
    b.sample(&mut n);
    assert!(!n.line_level(2));
    write(&mut b, 0x500, 4);
    b.sample(&mut n);
    assert!(!n.line_level(2));
}

// nRF52840 PS, UARTE — Transmission and reception, CONFIG and BAUDRATE.
#[test]
fn line_bits_and_dma_sampling() {
    let mut b = uart();
    b.ram[0] = 0x83;
    for (o, v) in [
        (0x56c, 30),
        (0x544, RAM),
        (0x548, 1),
        (0x534, RAM + 1),
        (0x538, 1),
        (0, 1),
        (8, 1),
    ] {
        write(&mut b, o, v)
    }
    b.receive(0, 0x42, true);
    b.ram[0] = 0;
    for (i, (tx, rx)) in [
        (0, 0),
        (1, 0),
        (1, 1),
        (0, 0),
        (0, 0),
        (0, 0),
        (0, 0),
        (0, 1),
        (1, 0),
        (1, 0),
        (1, 1),
        (1, 1),
    ]
    .into_iter()
    .enumerate()
    {
        b.advance(i as u64 * 64);
        assert_eq!((b.pads >> 6) & 1, tx, "TX bit {i}");
        assert_eq!((b.pads >> 8) & 1, rx, "RX bit {i}");
        assert_eq!(read(&mut b, 0x11c), 0);
        assert_eq!(read(&mut b, 0x108), 0);
    }
    b.advance(768);
    assert_eq!(read(&mut b, 0x11c), 1);
    assert_eq!(read(&mut b, 0x108), 1);
    assert_eq!(b.uart[0].output, [0x83]);
    b.advance(769);
    assert_eq!(b.ram[1], 0x42);
    assert!(b.write32(&(), U + 0x540, 1).is_err());
}
