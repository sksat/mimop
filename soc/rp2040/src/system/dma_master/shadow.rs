use super::*;
use mimop_core::state::SaveState;

thread_local! {
    static ORACLE: std::cell::RefCell<Option<Box<Rp2040System>>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn compare(s: &Rp2040System, end: Tick) {
    ORACLE.with_borrow_mut(|oracle| {
        let Some(r) = oracle else { return };
        while r.current_tick < end {
            r.step_one().unwrap();
        }
        assert_eq!(r.current_tick, end);
        assert_eq!(r.bus.snapshot_bank_state(), s.bus.snapshot_bank_state());
        assert!(r.bus.sram().as_slice() == s.bus.sram().as_slice());
        let state = |v: &Rp2040System| {
            postcard::to_allocvec(&(&v.dma, &v.periph.pio0, &v.periph.pio1, &v.resolved_gpio))
                .unwrap()
        };
        assert_eq!(state(r), state(s), "at {end:?}");
        if s.current_tick == end {
            assert_eq!(r.profile.to_json(), s.profile.to_json());
            assert!(s.save_state().unwrap() == r.save_state().unwrap());
        }
    });
}

fn run(s: &mut Rp2040System, ticks: u64) {
    let mut r = s.fork().unwrap();
    r.profile = s.profile.clone();
    ORACLE.set(Some(Box::new(r)));
    let end = Tick(s.current_tick.0 + ticks);
    s.run_until(end);
    compare(s, end);
    ORACLE.set(None);
}

#[test]
fn dma_shadow_chains() {
    let mut seed = 725u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 12
    };
    for case in 0..12 {
        let mut s = Rp2040System::new();
        s.bus.sram_mut().load(0x20000000, &[0x20, 0xbf]);
        s.core0.cpu.pc = 0x20000000;
        s.core0.clear_event();
        s.step_one();
        assert!(s.dma_alone());
        let a = rand() % 12;
        let b = (a + 1 + rand() % 11) % 12;
        let c = (0..12).find(|&i| i != a && i != b).unwrap();
        let ram = 0x20010000;
        let table = 0x20011000;
        let flags = 9 | (63 << 15) | (1 << 21);
        // §2.5.6.2. Vary trigger position and register order. The write
        // ring wraps over one alias group.
        let count = 1 + rand() % 8;
        let src = table + 4 * (rand() % 8);
        let dst = if case % 3 == 0 {
            0x50000438 + (rand() % 4) * 4096
        } else if case % 3 == 1 {
            // AL2: rewrite READ_ADDR in the RAM list with the next
            // element of a two-way indirection table.
            ram + 8
        } else {
            table + 32
        };
        let ctrl = flags | (c << 11) | (if case % 3 == 1 { 0 } else { rand() % 4 }) << 22;
        let (off, words) = match case % 3 {
            0 => (16, [ctrl, src, dst, count]),
            1 => (32, [ctrl, count, src, dst]),
            _ => (48, [ctrl, dst, count, src]),
        };
        for (i, v) in words.into_iter().enumerate() {
            s.bus.sram_mut().write32(ram + 4 * i as u32, v);
        }
        // A third channel restores the list pointer and chains to the first.
        if case % 3 == 1 {
            s.bus.sram_mut().write32(src, table + 32);
            s.bus.sram_mut().write32(table + 32, src);
        } else {
            s.bus.sram_mut().write32(src, ram);
        }
        let write = |s: &mut Rp2040System, o, v| s.dma.write_reg(o, v, WriteKind::Normal);
        write(&mut s, 0x434, 1 | (b << 1) | (15 << 5));
        s.bus.sram_mut().write32(table + 64, ram);
        write(&mut s, c * 64, table + 64);
        write(&mut s, c * 64 + 4, 0x50000000 + a * 64);
        write(&mut s, c * 64 + 8, 1);
        write(&mut s, c * 64 + 16, flags | (a << 11));
        write(&mut s, a * 64, ram);
        write(&mut s, a * 64 + 4, 0x50000000 + b * 64 + off);
        write(&mut s, a * 64 + 8, 4);
        write(
            &mut s,
            a * 64 + 12,
            flags | (a << 11) | 48 | (4 << 6) | (1 << 10),
        );
        s.periph.pio0.write_reg(
            0xc8,
            (9 + rand() % 16) << 16,
            WriteKind::Normal,
            s.current_tick,
        );
        s.periph.pio0.set_ctrl(1, s.current_tick);
        for i in 0..5 {
            run(&mut s, 1 + u64::from(rand() % 40));
            if i == 2 {
                s.restore_state(&s.save_state().unwrap()).unwrap();
            }
        }
        write(&mut s, 0x444, 1 << a);
        run(&mut s, 8);
    }
}

#[test]
fn dma_shadow_rewritten_list() {
    // §2.5.6.2. RAM supplies both the next list address and an indirect
    // source. The last transfer patches the next list before starting it.
    for alias in [0, 0x1000, 0x2000, 0x3000] {
        let mut s = Rp2040System::new();
        s.bus.sram_mut().load(0x20000000, &[0x20, 0xbf]);
        s.core0.cpu.pc = 0x20000000;
        s.core0.clear_event();
        s.step_one();
        let flags = 9 | (63 << 15) | (1 << 21);
        let table = 0x20010000;
        let first = table + 64;
        let second = first + 16;
        let put = |s: &mut Rp2040System, addr, v| s.bus.write32(&MasterId::Dma, addr, v).unwrap();
        for addr in [first, second] {
            put(&mut s, addr, table);
            put(&mut s, addr + 4, 0x50000080);
        }
        put(&mut s, table, table + 4);
        put(&mut s, table + 4, first);
        // AL2 sets the second channel's pointers, then triggers it.
        // CH1 patches CH2's read pointer. CH2 redirects CH0.
        for (o, v) in [
            (64 + 8, 1),
            (64 + 16, flags | (2 << 11)),
            (128 + 4, 0x50000000 + alias),
            (128 + 8, 1),
            (128 + 16, flags),
            (192, table),
            (196, table + 32),
            (200, 1),
            (204, 9 | (17 << 15) | (3 << 11)),
            (0, first),
            (4, 0x50000068),
            (8, 2),
            (12, flags | 48 | (1 << 10) | (3 << 6)),
        ] {
            s.dma.write_reg(o, v, WriteKind::Normal);
        }
        if alias != 0 {
            // Atomic aliases may change the next pointer arbitrarily.
            run(&mut s, 4);
            continue;
        }
        run(&mut s, 80);
        put(&mut s, table + 4, second);
        put(&mut s, second, table + 8);
        put(&mut s, table + 8, table + 12);
        put(&mut s, table + 12, first);
        run(&mut s, 37);
        assert!(s.dma.has_active_channels());
    }
}

#[test]
fn dma_trace_flash_epoch() {
    let mut s = Rp2040System::new();
    let flash = 0x10000100;
    let flags = 9 | (63 << 15);
    s.bus.flash_mut().load(flash, &[1, 0, 0, 0, 2, 0, 0, 0]);
    for (o, v) in [(0, flash), (4, 0x50000040), (8, 2), (12, flags | 48)] {
        s.dma.write_reg(o, v, WriteKind::Normal);
    }
    let start = s.dma.clone();
    let replay = |s: &mut Rp2040System| {
        s.dma = start.clone();
        s.bus.replay_dma(&mut s.dma, 0, 2, 0)
    };
    assert_eq!(replay(&mut s), 0);
    assert_eq!(replay(&mut s), 2);
    assert_eq!(s.dma.read_reg(64), 1);
    let snapshot = s.save_state().unwrap();
    s.restore_state(&snapshot).unwrap();
    assert_eq!(replay(&mut s), 0);
    assert_eq!(replay(&mut s), 2);
    s.bus.flash_mut().load(flash, &[3]);
    assert_eq!(replay(&mut s), 0);
    assert_eq!(replay(&mut s), 2);
    assert_eq!(s.dma.read_reg(64), 3);
    s.bus.set_xip_gate(false);
    assert_eq!(replay(&mut s), 0);
    s.bus.set_xip_gate(true);
    assert_eq!(replay(&mut s), 0);
    assert_eq!(replay(&mut s), 2);
}
