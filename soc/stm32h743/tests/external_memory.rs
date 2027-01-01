mod common;
use common::*;
use mimop_stm32h743::bus::ExternalMemory;
const FMC: u32 = 0x52004000;
const BANK: u32 = 0x60000000;
fn route(b: &mut Bus, port: u32, pins: &[u32]) {
    let a = 0x58020000 + port * 1024;
    for &p in pins {
        let v = r(b, a) & !(3 << (p * 2));
        w(b, a, v | 2 << (p * 2));
        let af = a + 32 + p / 8 * 4;
        let v = r(b, af) & !(15 << (p % 8 * 4));
        w(b, af, v | 12 << (p % 8 * 4));
    }
}
fn init(b: &mut Bus) {
    w(b, R + 0xd4, 4096);
    w(b, R + 0xe0, 0xff);
    route(b, 3, &[0, 1, 4, 5, 7, 14, 15]);
    route(b, 4, &[7, 8, 9, 10]);
    route(b, 5, &[0, 1, 2, 3, 4, 5, 12, 13, 14, 15]);
    route(b, 6, &[0, 1]);
}
// RM0433 §§22.6.1, 22.7.6 and Table 156.
#[test]
fn byte_sram() {
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    b.attach_fmc(1, ExternalMemory::sram(vec![0; 4096]))
        .unwrap();
    assert!(b.read32(&(), BANK).is_err());
    init(b);
    w(b, FMC, 0x80001001);
    w(b, BANK, 0x12345678);
    assert_eq!(r(b, BANK + 4096), 0x12345678);
    w(b, FMC, 0x81001001);
    assert!(b.read32(&(), BANK).is_err());
    let mut copy = s.fork().unwrap();
    assert_eq!(copy.cpu_read32(0xc0000000), Ok(0x12345678));
    copy.cpu_write32(FMC, 0x81000001).unwrap();
    assert!(copy.cpu_write32(0xc0000000, 0).is_err());
}

// RM0433 §22.8.6 and Table 196. Commands and addresses do not enter ECC.
#[test]
fn nand_ecc() {
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    b.attach_nand(vec![255; 131072]).unwrap();
    init(b);
    route(b, 3, &[11, 12]);
    route(b, 6, &[9]);
    w(b, FMC, 0x800030db);
    w(b, FMC + 0x80, 0x4c);
    let data = 0x80000000;
    let cmd = data + 65536;
    let addr = cmd + 65536;
    b.write8(&(), cmd, 0x80).unwrap();
    for _ in 0..5 {
        b.write8(&(), addr, 0).unwrap();
    }
    for i in 0..128 {
        b.write8(&(), data, u8::from(i == 0)).unwrap();
    }
    let mut copy = s.fork().unwrap();
    let b = copy.bus_mut();
    for _ in 128..256 {
        b.write8(&(), data, 0).unwrap();
    }
    let ecc = r(b, FMC + 0x94);
    assert_eq!(ecc.count_ones(), 11);
    b.write8(&(), cmd, 0x10).unwrap();
    w(b, FMC + 0x80, 12);
    assert_eq!(r(b, FMC + 0x94), 0);
    w(b, FMC + 0x80, 0x4c);
    b.write8(&(), cmd, 0).unwrap();
    for _ in 0..5 {
        b.write8(&(), addr, 0).unwrap();
    }
    b.write8(&(), cmd, 0x30).unwrap();
    for i in 0..256 {
        assert_eq!(b.read8(&(), data), Ok(u8::from(i == 0)));
    }
    assert_eq!(r(b, FMC + 0x94), ecc);
}

// RM0433 §22.9, Table 156. Clock start, PALL, eight refreshes, mode load.
#[test]
fn sdram_power_and_remap() {
    use mimop::time::Tick;
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    b.attach_sdram(1, vec![0; 1 << 20]).unwrap();
    init(b);
    route(b, 2, &[0, 4, 5]);
    route(b, 4, &[0]);
    route(b, 5, &[11]);
    route(b, 6, &[4, 8, 15]);
    w(b, FMC, 0x800030db);
    w(b, FMC + 0x140, 0x900);
    w(b, FMC + 0x148, 0x1111111);
    let cmd = FMC + 0x150;
    w(b, cmd, 17);
    assert!(b.read32(&(), 0xc0000000).is_err());
    let mut copy = s.fork().unwrap();
    let b = copy.bus_mut();
    b.sync(Tick(6400));
    w(b, cmd, 18);
    b.sync(Tick(6410));
    w(b, cmd, 19 | (7 << 5));
    b.sync(Tick(6450));
    w(b, cmd, 20 | (32 << 9));
    b.sync(Tick(6460));
    w(b, FMC + 0x154, 200);
    w(b, 0xc0000000, 42);
    assert_eq!(r(b, 0x70000000), 42);
    w(b, cmd, 21);
    assert_eq!(r(b, FMC + 0x158) & 6, 2);
    assert!(b.read32(&(), 0xc0000000).is_err());
    b.sync(Tick(10000));
    w(b, cmd, 16);
    b.sync(Tick(10100));
    assert_eq!(r(b, 0xc0000000), 42);
    // RM0433 §22.9. A long manual refresh can block two periodic requests.
    w(b, FMC + 0x148, 0xf000);
    w(b, FMC + 0x154, 0x4000 | 82);
    w(b, cmd, 18);
    b.sync(Tick(10104));
    w(b, cmd, 19 | (15 << 5));
    b.sync(Tick(10267));
    assert!(!b.irq_line(48));
    b.sync(Tick(10268));
    assert!(b.irq_line(48));
    w(b, FMC + 0x154, 1);
    assert!(!b.irq_line(48));
}

// RM0433 §22.7.6. NOR program unlock cycles use device addresses.
#[test]
fn nor_program() {
    let mut b = bus();
    b.attach_fmc(1, ExternalMemory::nor(vec![255; 65536]))
        .unwrap();
    init(&mut b);
    route(&mut b, 6, &[2, 3, 4, 5]);
    w(&mut b, FMC, 0x80001049);
    for (a, v) in [(0x555, 0xaa), (0x2aa, 0x55), (0x555, 0xa0), (3, 0x5a)] {
        b.write8(&(), BANK + a, v).unwrap();
    }
    assert_eq!(b.read8(&(), BANK + 3), Ok(0x5a));
}
