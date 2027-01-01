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

// RM0433 §§2, 15, 22.6.1. DMA1 fills code before the CPU branches to NE1.
#[test]
fn execute_dma_image() {
    use mimop::{state::SaveState, time::Tick};
    let mut step = program(&[0x4800, 0x4700, 1, 0x6000]);
    let b = step.bus_mut();
    b.attach_fmc(1, ExternalMemory::sram(vec![0; 4096]))
        .unwrap();
    init(b);
    w(b, FMC, 0x80001001);
    w(b, 0x24000000, 0xe7fe202a);
    w(b, R + 0xd8, 1);
    let cr = 0x40020010;
    w(b, cr + 4, 4);
    w(b, cr + 8, 0x24000000);
    w(b, cr + 12, BANK);
    w(b, cr, 0x691);
    assert_eq!(r(b, BANK), 0xe7fe202a);
    assert_eq!(step.peek(BANK, 4), Some(0xe7fe202a));
    let mut run = step.fork().unwrap();
    let mut chunks = step.fork().unwrap();
    let mut seed = 731u32;
    for _ in 0..12 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(step.current_tick().0 + 1 + u64::from(seed % 11));
        while step.current_tick() < end {
            assert!(step.step_one());
        }
        chunks.run_until(end);
    }
    run.run_until(step.current_tick());
    assert_eq!(step.cpu().reg.r[0], 42);
    assert!(step.save_state().unwrap() == run.save_state().unwrap());
    assert!(step.save_state().unwrap() == chunks.save_state().unwrap());
}

// RM0433 §22.7.6 MWID, STM32H743XIHx.xml. The upper lanes need ports H and I.
#[test]
fn tfbga_word_lanes() {
    use mimop_stm32h743::{Config, Package, Part};
    for package in [Package::Tfbga240, Package::Lqfp144] {
        let mut b = Bus::with_config(Config {
            part: Part::H743,
            package,
            hse_hz: None,
            hse_bypass: false,
            lse_hz: None,
        });
        b.attach_fmc(1, ExternalMemory::sram(vec![0; 4096]))
            .unwrap();
        init(&mut b);
        route(&mut b, 3, &[8, 9, 10]);
        route(&mut b, 4, &[0, 1, 11, 12, 13, 14, 15]);
        w(&mut b, FMC, 0x80001021);
        assert!(b.read32(&(), BANK).is_err());
        if package == Package::Tfbga240 {
            w(&mut b, R + 0xe0, 0x1ff);
            route(&mut b, 7, &[8, 9, 10, 11, 12, 13, 14, 15]);
            route(&mut b, 8, &[0, 1, 2, 3, 4, 5, 6, 7, 9, 10]);
            w(&mut b, BANK, 0x76543210);
            assert_eq!(r(&mut b, BANK), 0x76543210);
        }
    }
}

// PM0253 §§2.2, 4.8 and RM0433 §22.6. NE1 is Normal memory in the default map.
#[test]
fn external_cache_visibility() {
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    b.attach_fmc(1, ExternalMemory::sram(vec![0; 4096]))
        .unwrap();
    init(b);
    w(b, FMC, 0x80001001);
    b.enable_exact_cache();
    s.cpu_write32(0xe000ed14, 0x70200).unwrap();
    assert_eq!(s.cpu_read32(BANK), Ok(0));
    s.cpu_write32(BANK, 42).unwrap();
    assert_eq!(s.peek(BANK, 4), Some(0));
    let mut s = s.fork().unwrap();
    assert_eq!(s.cpu_read32(BANK), Ok(42));
    s.cpu_write32(0xe000ef68, BANK).unwrap();
    assert_eq!(s.peek(BANK, 4), Some(42));
    w(s.bus_mut(), BANK, 99);
    assert_eq!(s.cpu_read32(BANK), Ok(42));
    s.cpu_write32(0xe000ef5c, BANK).unwrap();
    assert_eq!(s.cpu_read32(BANK), Ok(99));
    w(s.bus_mut(), FMC, 0x81001001);
    s.cpu_write32(0xc0000000, 33).unwrap();
    assert_eq!(s.peek(0xc0000000, 4), Some(33));
}

// RM0433 §22.8 FMC_SR, STM32H743ZITx PG7 AF12. Latencies belong to the attached part.
#[test]
fn nand_ready_interrupt() {
    use mimop::time::Tick;
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    b.attach_timed_nand(vec![255; 131072], 5, 20, 45).unwrap();
    init(b);
    route(b, 3, &[11, 12]);
    route(b, 6, &[7, 9]);
    w(b, FMC, 0x800030db);
    w(b, FMC + 0x80, 12);
    w(b, FMC + 0x84, 0x28);
    let data = 0x80000000;
    let cmd = data + 65536;
    b.write8(&(), cmd, 0x80).unwrap();
    for _ in 0..5 {
        b.write8(&(), cmd + 65536, 0).unwrap();
    }
    b.write8(&(), data, 42).unwrap();
    b.write8(&(), cmd, 0x10).unwrap();
    assert_eq!(b.next_event(), Some(Tick(20)));
    assert!(b.irq_line(48));
    assert_eq!(r(b, FMC + 0x84) & 7, 4);
    w(b, FMC + 0x84, 8);
    b.write8(&(), cmd, 0x70).unwrap();
    assert_eq!(b.read8(&(), data), Ok(0x80));
    s.run_until(Tick(10));
    let mut copy = s.fork().unwrap();
    copy.run_until(Tick(19));
    assert_eq!(copy.bus_mut().nand_image().unwrap()[0], 255);
    assert!(!copy.bus_mut().irq_line(48));
    copy.run_until(Tick(20));
    for _ in 0..10 {
        assert!(s.step_one());
    }
    for b in [s.bus_mut(), copy.bus_mut()] {
        assert_eq!(b.nand_image().unwrap()[0], 42);
        assert_eq!(b.read8(&(), data), Ok(0xc0));
        assert_eq!(r(b, FMC + 0x84) & 7, 3);
        assert!(b.irq_line(48));
        w(b, FMC + 0x84, 8);
        assert!(!b.irq_line(48));
    }
}

// RM0433 §22.7.4 figures 99–111, §22.7.5 and FMC_BTR1.
// One byte read, zero contention, fmc_ker_ck = CPU clock.
#[test]
fn static_bank_timing() {
    for (mode, ticks) in [(0, 5), (1, 5), (2, 5), (3, 9)] {
        let mut s = program(&[0x4801, 0x7801, 0xe7fe, 0, 0, 0x6000]);
        let b = s.bus_mut();
        let nor = mode == 1 || mode == 2;
        b.attach_fmc(
            1,
            if nor {
                ExternalMemory::nor(vec![42; 65536])
            } else {
                ExternalMemory::sram(vec![42; 4096])
            },
        )
        .unwrap();
        init(b);
        route(b, 6, &[2, 3, 4, 5]);
        w(b, FMC + 4, mode << 28 | 0x342);
        w(b, FMC, if nor { 0x80005049 } else { 0x80005001 });
        assert!(s.step_one());
        let before = s.current_tick().0;
        assert!(s.step_one());
        assert_eq!(s.cpu().reg.r[1], 42);
        assert_eq!(s.current_tick().0 - before, ticks);
    }
    let mut s = program(&[0x4801, 0x6801, 0xe7fe, 0, 0, 0x6000]);
    let b = s.bus_mut();
    b.attach_fmc(1, ExternalMemory::nor(vec![42; 65536]))
        .unwrap();
    init(b);
    route(b, 3, &[3]);
    route(b, 6, &[2, 3, 4, 5]);
    w(b, FMC + 4, 0x01200000);
    w(b, FMC, 0x80001149);
    assert!(s.step_one());
    let before = s.current_tick().0;
    assert!(s.step_one());
    assert_eq!(s.cpu().reg.r[1], 0x2a2a2a2a);
    // One address clock, DATLAT+2, four data clocks at CLKDIV+1.
    assert_eq!(s.current_tick().0 - before, (1 + 3 + 4) * 3);
}

// RM0433 §22.6.1 and PM0253 §2.2. Multi-access preflight must preserve device state.
#[test]
fn external_probe_and_unaligned_load() {
    use mimop::bus::{AccessWidth, BusAccessKind};
    let mut s = program(&[0x4801, 0x6801, 0xe7fe, 0, 1, 0x6000]);
    let b = s.bus_mut();
    let mut bytes = vec![0; 4096];
    bytes[1..5].copy_from_slice(&42u32.to_le_bytes());
    b.attach_fmc(1, ExternalMemory::sram(bytes)).unwrap();
    init(b);
    w(b, FMC, 0x80000001);
    assert!(
        b.probe(&(), BANK, AccessWidth::Word, BusAccessKind::Read)
            .is_ok()
    );
    assert!(
        b.probe(&(), BANK, AccessWidth::Word, BusAccessKind::Write)
            .is_err()
    );
    w(b, FMC, 0x80001001);
    assert!(
        b.probe(&(), BANK, AccessWidth::Word, BusAccessKind::Write)
            .is_ok()
    );
    assert!(s.step_one());
    assert!(s.step_one());
    assert_eq!(s.cpu().reg.r[1], 42);
}
