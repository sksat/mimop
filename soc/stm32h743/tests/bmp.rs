use mimop_cortex_m::debug::DebugExecution;
mod common;
use mimop_bmp::{DapTarget, serve};
use mimop_core::arm::core_debug::*;
use mimop_stm32h743::system::bmp::Target;

fn target() -> Target {
    Target::new(common::program(&[0x3001, 0xe7fd]))
}
fn read(t: &mut Target, ap: u8, a: u32) -> u32 {
    let mut b = [0; 4];
    assert!(t.read(ap, a, &mut b), "{a:x}");
    u32::from_le_bytes(b)
}
fn write(t: &mut Target, a: u32, v: u32) {
    assert!(t.write(0, a, &v.to_le_bytes()), "{a:x}")
}
fn reg(t: &mut Target, id: u32) -> u32 {
    write(t, DCRSR_ADDR, id);
    read(t, 0, DCRDR_ADDR)
}
#[test]
fn discovery() {
    let mut out = vec![];
    let mut t = serve(target(), &b"!HL0000000450000000#!Hd00ff0004#"[..], &mut out).unwrap();
    assert!(out.ends_with(b"&Kf0000000#"));
    for (i, id, base) in [
        (0, 0x84770001, 0xe00fe003),
        (1, 0x84770001, 0xe00fe003),
        (2, 0x54770002, 0xe00e0003),
    ] {
        let ap = Target::ap(i).unwrap();
        assert_eq!((ap.idr, ap.base), (id, base));
    }
    let root = Target::ap(0).unwrap().base & !4095;
    let entry = |t: &mut Target, base: u32, i: u32| {
        let e = read(t, 0, base + i * 4);
        assert_eq!(e & 3, 3);
        base.wrapping_add(e & !4095)
    };
    let m7 = entry(&mut t, root, 0);
    assert_eq!(m7, 0xe00ff000);
    assert_eq!(read(&mut t, 0, root + 4), 0);
    for (base, class, designer, part) in [
        (root, 1, 0x20, 0x450),
        (m7, 1, 0x43b, 0x4c7),
        (0xe000e000, 14, 0x43b, 12),
        (0xe0001000, 14, 0x43b, 2),
        (0xe0002000, 14, 0x43b, 14),
    ] {
        let p = |t: &mut Target, o| read(t, 0, base + o);
        assert_eq!(p(&mut t, 0xff4) >> 4, class);
        assert_ne!(p(&mut t, 0xfe8) & 8, 0);
        let mid = p(&mut t, 0xfe4);
        assert_eq!(p(&mut t, 0xfe0) | ((mid & 15) << 8), part);
        assert_eq!(
            p(&mut t, 0xfd0) << 8 | (p(&mut t, 0xfe8) & 7) << 4 | mid >> 4,
            designer
        );
    }
    for (i, page) in [0xe000e000, 0xe0001000, 0xe0002000].into_iter().enumerate() {
        assert_eq!(entry(&mut t, m7, i as u32), page)
    }
    assert_eq!(read(&mut t, 0, 0xe000ed00), 0x411fc271);
    assert_eq!(read(&mut t, 0, 0xe000ef40), 0x1011_0221);
}
#[test]
fn debug_apb() {
    let mut t = target();
    for o in [0, 4, 8, 0xff4, 0x1000, 0x1fe0, 0x4fcc, 0x13fcc] {
        assert_eq!(
            read(&mut t, 0, 0x5c000000 + o),
            read(&mut t, 2, 0xe00e0000 + o)
        )
    }
    assert_eq!(read(&mut t, 0, 0x5c001000) & 4095, 0x450);
    assert!(t.write(2, 0xe00e1004, &0x600000u32.to_le_bytes()));
    for (ap, a) in [(2, 0xe00e1004), (0, 0x5c001004)] {
        assert_eq!(read(&mut t, ap, a), 0x600000)
    }
    write(&mut t, 0x5c001004, 1);
    assert_eq!(read(&mut t, 2, 0xe00e1004), 1);
}
#[test]
fn run_control() {
    let mut t = target();
    write(&mut t, DHCSR_ADDR, 0xa05f0003);
    assert_ne!(read(&mut t, 0, DHCSR_ADDR) & dhcsr::S_HALT, 0);
    assert_eq!(reg(&mut t, 15), 0x08000100);
    assert_eq!(reg(&mut t, 13), 0x20005000);
    for (id, v) in [(0x40, 123), (0x21, 0x40000000), (0x14, 0x01018001)] {
        write(&mut t, DCRDR_ADDR, v);
        write(&mut t, DCRSR_ADDR, id | 0x10000);
        assert_eq!(reg(&mut t, id), v);
    }
    write(&mut t, DCRDR_ADDR, 0x01018101);
    write(&mut t, DCRSR_ADDR, 0x10014);
    assert_eq!(reg(&mut t, 0x14), 0x01018001);
    write(&mut t, FP_COMP_BASE, 0x08000103);
    write(&mut t, FP_CTRL_ADDR, 1);
    assert_eq!(read(&mut t, 0, FP_CTRL_ADDR) & 3, 0);
    write(&mut t, FP_CTRL_ADDR, 3);
    write(&mut t, DHCSR_ADDR, 0xa05f0001);
    assert!(!t.poll());
    assert_eq!(reg(&mut t, 15), 0x08000102);
    write(&mut t, DHCSR_ADDR, 0xa05f0005);
    assert_eq!(reg(&mut t, 15), 0x08000100);
    write(&mut t, DEMCR_ADDR, 1);
    write(&mut t, 0xe000ed0c, 0x05fa0004);
    assert_ne!(read(&mut t, 0, DHCSR_ADDR) & dhcsr::S_HALT, 0);
    assert_eq!(reg(&mut t, 15), 0x08000100);
    assert_eq!(reg(&mut t, 0), 0);
}

#[test]
fn systick_observation_preserves_countflag() {
    let mut t = target();
    write(&mut t, 0xe000e014, 2);
    write(&mut t, 0xe000e010, 5);
    assert!(t.poll());
    for _ in 0..2 {
        assert_eq!(read(&mut t, 0, 0xe000e010), 0x10005)
    }
    assert_eq!(read(&mut t, 0, 0xe000e01c), 0x3e8);
}

#[test]
fn trace_discovery() {
    let mut t = target();
    for (ap, base) in [(0, 0x5c000000), (2, 0xe00e0000), (0, 0xe00e0000)] {
        let mut offsets = vec![];
        for i in 0..16 {
            let entry = read(&mut t, ap, base + i * 4);
            if entry == 0 {
                break;
            }
            assert_eq!(entry & 3, 3);
            offsets.push(entry & !4095);
        }
        assert_eq!(offsets, [0x1000, 0x3000, 0x4000, 0x13000, 0x15000]);
        for o in [0x4000, 0x13000] {
            assert_eq!(read(&mut t, ap, base + o + 0xfcc), 0x12);
            assert_eq!(read(&mut t, ap, base + o + 0xff4), 0x90);
        }
    }
}

fn set_reg(t: &mut Target, id: u32, v: u32) {
    write(t, DCRDR_ADDR, v);
    write(t, DCRSR_ADDR, 0x10000 | id);
}

#[test]
fn bkpt_returns_from_ram_twice() {
    let mut t = target();
    let ram = 0x24000000;
    write(&mut t, DHCSR_ADDR, DHCSR_DBGKEY | 3);
    write(&mut t, ram, 0xbf00_be00);
    write(&mut t, ram + 4, 0x4770_3001);
    set_reg(&mut t, 14, ram | 1);
    for n in [7, 19] {
        set_reg(&mut t, 0, n);
        set_reg(&mut t, 15, ram + 4);
        write(&mut t, DFSR_ADDR, u32::MAX);
        let start = t.memory(0).unwrap().current_tick().0;
        write(&mut t, DHCSR_ADDR, DHCSR_DBGKEY | 1);
        assert!(!t.poll());
        assert_ne!(read(&mut t, 0, DHCSR_ADDR) & dhcsr::S_HALT, 0);
        assert_eq!(read(&mut t, 0, DFSR_ADDR), DFSR_BKPT);
        assert_eq!(reg(&mut t, 15), ram);
        assert_eq!(reg(&mut t, 0), n + 1);
        assert_eq!(t.memory(0).unwrap().current_tick().0, start + 2);
    }
    write(&mut t, DFSR_ADDR, u32::MAX);
    write(&mut t, DHCSR_ADDR, DHCSR_DBGKEY | 5);
    assert_eq!(read(&mut t, 0, DFSR_ADDR), DFSR_BKPT);
    write(&mut t, DFSR_ADDR, u32::MAX);
    write(&mut t, DHCSR_ADDR, DHCSR_DBGKEY);
    assert!(!t.poll());
    assert_eq!(read(&mut t, 0, DFSR_ADDR), 0);
    assert_ne!(reg(&mut t, 15), ram + 2);
}

#[test]
fn ram_loader_erases_and_programs_a_flash_word() {
    const RAM: u32 = 0x2400_0000;
    const SECTOR: u32 = 0x0802_0000;
    const FLASH: u32 = 0x5200_2000;
    const BUFFER: u32 = RAM + 0x1000;

    // Exercise the loader's register sequence from AXI SRAM with both banks locked.
    #[rustfmt::skip]
    let init: &[u16] = &[
        0x2701, 0x023f, 0x6037, // Request FLASHITFEN on the C2 view.
        0x6807, 0xf047, 0x0707, 0x6007, // Raise ACR latency.
        0x6145, 0x6043, 0x6044, // Clear flags and unlock bank 1.
        0xf8c0, 0x5114, 0xf8c0, 0x3104, 0xf8c0, 0x4104, 0x4770,
    ];
    #[rustfmt::skip]
    let erase: &[u16] = &[
        0xf240, 0x1704, 0x60c7, 0x3780, 0x60c7, // Select sector 1 then set START.
        0x6907, 0x077f, 0xd4fc, // Wait for SR.QW to clear.
        0x2700, 0x60c7, 0x4770,
    ];
    #[rustfmt::skip]
    let program: &[u16] = &[
        0x6145, 0x2702, 0x60c7, // Clear flags and set PG.
        0x2604, 0xca18, 0xc118, 0x3e01, 0xd1fb, // Copy four pairs of words.
        0xf3bf, 0x8f4f, 0x6907, 0x077f, 0xd4fc, // Drain stores and wait for QW.
        0x60c6, 0x2701, 0x60c7, 0xf8c0, 0x710c, 0x4770, // Clear PG and relock both banks.
    ];
    let mut t = target();
    write(&mut t, DHCSR_ADDR, DHCSR_DBGKEY | 3);
    write(&mut t, RAM, 0xbf00_be00);
    write(&mut t, SECTOR, 0);
    let data = std::array::from_fn::<_, 32, _>(|i| (i * 7) as u8);
    assert!(t.write(0, BUFFER, &data));
    for (id, v) in [
        FLASH, SECTOR, BUFFER, 0x45670123, 0xcdef89ab, 0x0fef0000, 0x58024594,
    ]
    .into_iter()
    .enumerate()
    {
        set_reg(&mut t, id as u32, v);
    }
    set_reg(&mut t, 14, RAM | 1);
    let call = |t: &mut Target, code: &[u16]| {
        let bytes: Vec<_> = code.iter().flat_map(|op| op.to_le_bytes()).collect();
        assert!(t.write(0, RAM + 32, &bytes));
        set_reg(t, 15, RAM + 32);
        write(t, DFSR_ADDR, u32::MAX);
        write(t, DHCSR_ADDR, DHCSR_DBGKEY | 1);
        assert!((0..130_000).any(|_| !t.poll()));
        assert_eq!(reg(t, 15), RAM);
        assert_eq!(read(t, 0, DFSR_ADDR), DFSR_BKPT);
    };
    call(&mut t, init);
    assert_eq!(read(&mut t, 0, FLASH + 0x10c) & 1, 0);
    call(&mut t, erase);
    assert_eq!(read(&mut t, 0, SECTOR), u32::MAX);
    call(&mut t, program);
    let mut out = [0; 32];
    assert!(t.read(0, SECTOR, &mut out));
    assert_eq!(out, data);
    for cr in [FLASH + 12, FLASH + 0x10c] {
        assert_eq!(read(&mut t, 0, cr) & 1, 1);
    }
}

#[test]
fn deadline_limits_poll_and_debug_steps() {
    let mut t = target();
    t.set_deadline(|tick, _| if tick == 0 { 100 } else { 3 });
    write(&mut t, DHCSR_ADDR, 0xa05f0001);
    while t.poll() {}
    write(&mut t, DHCSR_ADDR, 0xa05f0003);
    assert_eq!(reg(&mut t, 0), 2);
    write(&mut t, DHCSR_ADDR, 0xa05f0005);
    assert_eq!(reg(&mut t, 15), 0x08000102);
}

#[test]
fn a_failed_system_returns_from_poll() {
    let mut t = target();
    write(&mut t, 0x2400_0000, 0xdead_dead);
    set_reg(&mut t, 15, 0x2400_0000);
    write(&mut t, DHCSR_ADDR, DHCSR_DBGKEY);
    for _ in 0..4 {
        t.poll();
    }
}
#[test]
fn locked_array_is_not_a_debug_patch() {
    let mut t = target();
    let a = 0x08004000;
    let before = read(&mut t, 0, a);
    let _ = t.write(0, a, &[0; 4]);
    assert_eq!(read(&mut t, 0, a), before);
}
